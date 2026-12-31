//! SALSA-3-41 live stage heartbeat — the attribution read plus its pure
//! classification and presentation.
//!
//! The model gateway appends one `model_gateway_attribution` row per
//! completed model call, so an open probabilistic stage emits a
//! near-real-time durable signal long before its evidence envelope
//! lands (operator incident 2026-12-03: 17+ frozen minutes while the
//! stage completed 106 calls). This module reads that signal: one
//! SELECT-only batched query per page render over exactly the rendered
//! non-terminal run ids (never per-run), on the dashboard's
//! session-read-only pool — the same `default_transaction_read_only`
//! enforcement as every other dashboard read. Everything else here is
//! pure in its arguments (explicit `now`, no clock, no I/O), matching
//! the `present`/`progress` module conventions.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};

use crate::present;

/// Heartbeat liveness threshold (ticket §2.4): an open stage whose most
/// recent completed model call is two minutes old or older classifies
/// as `stalled`; younger classifies as `active`. The observed healthy
/// cadence is ~20 seconds per call, so two minutes of silence is
/// several missed beats.
pub(crate) const STALLED_AFTER_SECONDS: i64 = 120;

/// The one batched heartbeat query (AC2): per `(request_id, stage_id)`
/// over the bound id set — call count, summed cost, the most recent
/// `model` value, summed tokens (cheaply available in the same
/// aggregate), and the most recent `recorded_at`. `request_id` and
/// `stage_id` are TEXT by schema design; ordering is oldest-first per
/// run so the newest group is last.
const HEARTBEAT_SQL: &str = "SELECT request_id, stage_id, \
     COUNT(*)::bigint AS calls, \
     SUM(cost_usd)::double precision AS cost_usd, \
     (ARRAY_AGG(model ORDER BY recorded_at DESC, invocation_id DESC))[1] AS model, \
     SUM(input_tokens)::bigint AS input_tokens, \
     SUM(output_tokens)::bigint AS output_tokens, \
     (EXTRACT(epoch FROM MAX(recorded_at)) * 1000000)::bigint AS last_recorded_at_us \
     FROM model_gateway_attribution WHERE request_id = ANY($1) \
     GROUP BY request_id, stage_id \
     ORDER BY MAX(recorded_at) ASC, request_id ASC, stage_id ASC";

/// One `(request_id, stage_id)` attribution rollup — the durable
/// heartbeat of one stage attempt's model calls.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StageHeartbeat {
    pub(crate) stage_id: String,
    pub(crate) model: String,
    pub(crate) calls: i64,
    pub(crate) cost_usd: f64,
    pub(crate) input_tokens: i64,
    pub(crate) output_tokens: i64,
    pub(crate) last_recorded_at: DateTime<Utc>,
}

/// Fetches the per-stage heartbeat rollups for `request_ids`, grouped
/// by run id (oldest group first). One batched SELECT for the whole
/// set; zero queries when the set is empty.
///
/// # Errors
///
/// Propagates connection/query failures; a `recorded_at` outside
/// chrono's representable range (impossible for real clocks) is a
/// decode error, never a silently wrong timestamp.
pub(crate) async fn stage_heartbeats(
    pool: &PgPool,
    request_ids: &[String],
) -> Result<HashMap<String, Vec<StageHeartbeat>>, sqlx::Error> {
    if request_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(HEARTBEAT_SQL)
        .bind(request_ids)
        .fetch_all(pool)
        .await?;
    let mut grouped: HashMap<String, Vec<StageHeartbeat>> = HashMap::new();
    for row in &rows {
        let request_id: String = row.try_get("request_id")?;
        let last_recorded_at_us: i64 = row.try_get("last_recorded_at_us")?;
        let last_recorded_at =
            DateTime::from_timestamp_micros(last_recorded_at_us).ok_or_else(|| {
                sqlx::Error::Decode(
                    format!("recorded_at out of chrono range for request {request_id}").into(),
                )
            })?;
        let heartbeat = StageHeartbeat {
            stage_id: row.try_get("stage_id")?,
            model: row.try_get("model")?,
            calls: row.try_get("calls")?,
            cost_usd: row.try_get("cost_usd")?,
            input_tokens: row.try_get("input_tokens")?,
            output_tokens: row.try_get("output_tokens")?,
            last_recorded_at,
        };
        grouped.entry(request_id).or_default().push(heartbeat);
    }
    Ok(grouped)
}

/// Heartbeat liveness of an open stage — a pure function of
/// `(now, last_activity)` (AC3). `Starting` when no model call has been
/// attributed yet; `Active` under the two-minute threshold; `Stalled`
/// at or past it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeartbeatState {
    Starting,
    Active,
    Stalled,
}

pub(crate) fn classify(now: DateTime<Utc>, last_activity: Option<DateTime<Utc>>) -> HeartbeatState {
    match last_activity {
        None => HeartbeatState::Starting,
        Some(at) if (now - at).num_seconds() < STALLED_AFTER_SECONDS => HeartbeatState::Active,
        Some(_) => HeartbeatState::Stalled,
    }
}

/// Display-ready heartbeat for one rendered in-flight run: the badge
/// (state + relative last-call age, existing severity colors — stalled
/// is amber) and the pre-formatted index/detail summary lines. The
/// `signature` folds into the row fingerprint so a new attribution row
/// is a material change (AC5); ages are excluded from it, so pure clock
/// advance inside one state never reads as change.
#[derive(Debug, Clone)]
pub(crate) struct HeartbeatView {
    pub(crate) badge_class: &'static str,
    pub(crate) badge_label: String,
    /// Index cell summary: `2 calls · $1.75`. Empty while starting.
    pub(crate) line: String,
    /// Detail line: model, calls, spend, tokens. Empty while starting.
    pub(crate) detail_line: String,
    /// RFC 3339 instant of the newest call for `title`; empty while
    /// starting.
    pub(crate) last_call_at: String,
    pub(crate) signature: String,
}

/// Derives the heartbeat view for one in-flight run from its attribution
/// rollups. The open stage's heartbeat is the newest `(stage_id)` group:
/// new calls can only land on the stage currently running, and closed
/// stages' durable rows already carry their final spend. Zero groups is
/// the honest `starting` state (ticket §2.4).
pub(crate) fn heartbeat_view(groups: &[StageHeartbeat], now: DateTime<Utc>) -> HeartbeatView {
    let Some(newest) = groups.iter().max_by_key(|group| group.last_recorded_at) else {
        return HeartbeatView {
            badge_class: "",
            badge_label: "starting".to_owned(),
            line: String::new(),
            detail_line: String::new(),
            last_call_at: String::new(),
            signature: "hb:starting".to_owned(),
        };
    };
    let (state, badge_class) = match classify(now, Some(newest.last_recorded_at)) {
        HeartbeatState::Active => ("active", "working"),
        // Amber: attention, not a refusal (MAMBO-8-01 §2.2.4).
        _ => ("stalled", "warn"),
    };
    let age = present::relative_age(now, newest.last_recorded_at);
    let cost = present::format_usd(newest.cost_usd);
    let calls = if newest.calls == 1 {
        "1 call".to_owned()
    } else {
        format!("{} calls", newest.calls)
    };
    HeartbeatView {
        badge_class,
        badge_label: format!("{state} {age}"),
        line: format!("{calls} · {cost}"),
        detail_line: format!(
            "model {} · {calls} · {cost} · {} in / {} out tokens",
            newest.model,
            present::group_i64(newest.input_tokens),
            present::group_i64(newest.output_tokens),
        ),
        last_call_at: newest
            .last_recorded_at
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        signature: format!(
            "hb:{state}:{}:{:.6}:{}",
            newest.calls,
            newest.cost_usd,
            newest.last_recorded_at.timestamp_micros(),
        ),
    }
}

/// Default orphan threshold (MAMBO-8163-02): 90 minutes, strictly above
/// the 4500-second stage wall-time ceiling. An unclosed stage older than
/// this has no live signal and is classified `orphaned`.
pub(crate) const DEFAULT_ORPHAN_THRESHOLD_SECS: u64 = 5400;

/// Environment override for the orphan threshold, in seconds.
pub(crate) const ORPHAN_THRESHOLD_ENV: &str = "MAMBO_DASHBOARD_ORPHAN_SECONDS";

/// Pure parser for the `MAMBO_DASHBOARD_ORPHAN_SECONDS` override: unset,
/// blank, non-numeric, non-positive, and out-of-range values all fall back
/// to [`DEFAULT_ORPHAN_THRESHOLD_SECS`]. The thin `std::env::var` wrapper
/// lives at the API handler layer so this stays a pure function of its
/// argument.
pub(crate) fn orphan_threshold_secs(raw: Option<&str>) -> u64 {
    raw.and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|secs| *secs > 0)
        .unwrap_or(DEFAULT_ORPHAN_THRESHOLD_SECS)
}

/// Liveness classification of an unclosed stage operation (MAMBO-8163-02):
/// live while `now - last_signal <= threshold_secs`, orphaned otherwise. A
/// missing signal is never live — an unclosed stage with no dispatch time
/// and no heartbeat cannot be proven alive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Liveness {
    /// The newest signal is within the configured orphan threshold.
    Live,
    /// The unclosed stage has been silent past the threshold, or has no
    /// signal at all.
    Orphaned,
}

/// Pure liveness classifier: `Live` iff `now - last_signal <= threshold_secs`;
/// `None` (no signal) is always `Orphaned`. A future signal (negative
/// elapsed) stays live rather than wrapping or classifying stale.
pub(crate) fn classify_liveness(
    last_signal: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    threshold_secs: u64,
) -> Liveness {
    let Some(signal) = last_signal else {
        return Liveness::Orphaned;
    };
    let elapsed = (now - signal).num_seconds();
    if elapsed <= 0 || elapsed.cast_unsigned() <= threshold_secs {
        Liveness::Live
    } else {
        Liveness::Orphaned
    }
}

/// Pure `last_signal` rule (MAMBO-8163-02): the maximum of the dispatch
/// instant and the newest heartbeat instant, whichever are present. A
/// zero-call `Starting` stage keeps its `dispatched_at` signal.
pub(crate) fn compute_last_signal(
    dispatched_at: Option<DateTime<Utc>>,
    newest_beat_at: Option<DateTime<Utc>>,
) -> Option<DateTime<Utc>> {
    match (dispatched_at, newest_beat_at) {
        (Some(dispatched), Some(beat)) => Some(dispatched.max(beat)),
        (Some(dispatched), None) => Some(dispatched),
        (None, Some(beat)) => Some(beat),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(epoch: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(epoch, 0).unwrap()
    }

    fn beat(stage_id: &str, calls: i64, cost_usd: f64, last: i64) -> StageHeartbeat {
        StageHeartbeat {
            stage_id: stage_id.to_owned(),
            model: "test-model".to_owned(),
            calls,
            cost_usd,
            input_tokens: 1500,
            output_tokens: 300,
            last_recorded_at: at(last),
        }
    }

    const NOW: i64 = 1_767_000_000;

    /// AC3 boundary: 1m59s since the last call is `active`, 2m00s is
    /// `stalled`; no call at all is `starting`.
    #[test]
    fn classify_boundaries_at_one_fifty_nine_and_two_minutes() {
        let now = at(NOW);
        assert_eq!(classify(now, None), HeartbeatState::Starting);
        assert_eq!(classify(now, Some(now)), HeartbeatState::Active);
        assert_eq!(
            classify(now, Some(at(NOW - 119))),
            HeartbeatState::Active,
            "1m59s since the last call is still active"
        );
        assert_eq!(
            classify(now, Some(at(NOW - STALLED_AFTER_SECONDS))),
            HeartbeatState::Stalled,
            "exactly 2m00s of silence is stalled"
        );
        assert_eq!(classify(now, Some(at(NOW - 3600))), HeartbeatState::Stalled);
    }

    #[test]
    fn starting_view_has_neutral_badge_and_no_summary_lines() {
        let view = heartbeat_view(&[], at(NOW));
        assert_eq!(view.badge_class, "");
        assert_eq!(view.badge_label, "starting");
        assert!(view.line.is_empty());
        assert!(view.detail_line.is_empty());
        assert!(view.last_call_at.is_empty());
        assert_eq!(view.signature, "hb:starting");
    }

    /// The open stage's heartbeat is the newest group; its calls, spend,
    /// model, tokens, and relative age render pre-formatted (AC1).
    #[test]
    fn view_uses_the_newest_group_and_formats_calls_spend_and_age() {
        let groups = [
            beat("stage-closed", 9, 9.99, NOW - 900),
            beat("stage-open", 2, 1.75, NOW - 12),
        ];
        let view = heartbeat_view(&groups, at(NOW));
        assert_eq!(view.badge_class, "working");
        assert_eq!(view.badge_label, "active 12s ago");
        assert_eq!(view.line, "2 calls · $1.75");
        assert_eq!(
            view.detail_line,
            "model test-model · 2 calls · $1.75 · 1,500 in / 300 out tokens"
        );
        assert!(view.last_call_at.ends_with('Z'), "RFC 3339 title instant");
    }

    #[test]
    fn stalled_view_is_amber_with_the_age_in_the_badge() {
        let groups = [beat("stage-open", 106, 4.81, NOW - 1020)];
        let view = heartbeat_view(&groups, at(NOW));
        assert_eq!(view.badge_class, "warn", "amber attention class");
        assert_eq!(view.badge_label, "stalled 17m ago");
        assert_eq!(view.line, "106 calls · $4.81");
    }

    #[test]
    fn single_call_is_not_pluralized() {
        let view = heartbeat_view(&[beat("s", 1, 0.05, NOW - 5)], at(NOW));
        assert_eq!(view.line, "1 call · $0.05");
    }

    /// AC5 at the pure level: a new attribution row (more calls / newer
    /// `recorded_at`) changes the signature; pure clock advance within
    /// one state does not.
    #[test]
    fn signature_tracks_attribution_change_not_clock_advance() {
        let before = heartbeat_view(&[beat("s", 2, 1.75, NOW - 12)], at(NOW));
        let later = heartbeat_view(&[beat("s", 2, 1.75, NOW - 12)], at(NOW + 30));
        assert_eq!(
            before.signature, later.signature,
            "clock-only advance inside the active window"
        );
        let landed = heartbeat_view(&[beat("s", 3, 1.95, NOW + 10)], at(NOW + 30));
        assert_ne!(before.signature, landed.signature);
        // Crossing into stalled is a material change (the badge flips).
        let stalled = heartbeat_view(&[beat("s", 2, 1.75, NOW - 12)], at(NOW + 300));
        assert_ne!(before.signature, stalled.signature);
        // Starting → first call is material too.
        assert_ne!(heartbeat_view(&[], at(NOW)).signature, before.signature);
    }

    /// AC2 shape: exactly one batched SELECT over the bound id array,
    /// aggregated per `(request_id, stage_id)` — no second statement, no
    /// per-run query.
    #[test]
    fn heartbeat_sql_is_one_batched_select_per_stage_group() {
        assert!(HEARTBEAT_SQL.starts_with("SELECT "));
        assert_eq!(HEARTBEAT_SQL.matches("SELECT").count(), 1);
        assert!(!HEARTBEAT_SQL.contains(';'), "a single statement");
        assert!(HEARTBEAT_SQL.contains("FROM model_gateway_attribution"));
        assert!(HEARTBEAT_SQL.contains("WHERE request_id = ANY($1)"));
        assert!(HEARTBEAT_SQL.contains("GROUP BY request_id, stage_id"));
        for aggregate in [
            "COUNT(*)",
            "SUM(cost_usd)",
            "MAX(recorded_at)",
            "SUM(input_tokens)",
            "SUM(output_tokens)",
        ] {
            assert!(HEARTBEAT_SQL.contains(aggregate), "{aggregate} aggregated");
        }
    }

    /// An empty id set issues zero queries: the call succeeds against an
    /// unreachable pool.
    #[tokio::test]
    async fn empty_id_set_never_touches_the_pool() {
        let pool = crate::read_only_pool("postgres://factory_boot_probe@127.0.0.1:1/void")
            .expect("parseable URL");
        let map = stage_heartbeats(&pool, &[])
            .await
            .expect("no query, no failure");
        assert!(map.is_empty());
    }

    // -- MAMBO-8163-02 pure liveness seams -------------------------------

    /// Bar: 75m ⇒ live; exactly 5400s ⇒ live; 5401s ⇒ orphaned; None ⇒
    /// orphaned. The boundary is inclusive on the threshold.
    #[test]
    fn classify_liveness_boundaries_and_missing_signal() {
        let now = at(NOW);
        let threshold = DEFAULT_ORPHAN_THRESHOLD_SECS;
        assert_eq!(threshold, 5400);
        assert_eq!(
            classify_liveness(Some(now - chrono::Duration::minutes(75)), now, threshold),
            Liveness::Live,
            "a valid 75m stage remains live"
        );
        assert_eq!(
            classify_liveness(Some(now - chrono::Duration::seconds(5400)), now, threshold),
            Liveness::Live,
            "exactly 5400s is live (now - signal <= threshold)"
        );
        assert_eq!(
            classify_liveness(Some(now - chrono::Duration::seconds(5401)), now, threshold),
            Liveness::Orphaned,
            "5401s strictly exceeds the 5400s threshold"
        );
        assert_eq!(
            classify_liveness(None, now, threshold),
            Liveness::Orphaned,
            "no signal at all is orphaned"
        );
        assert_eq!(
            classify_liveness(Some(now), now, 0),
            Liveness::Live,
            "a zero threshold still treats an instant signal as live"
        );
        assert_eq!(
            classify_liveness(Some(now - chrono::Duration::seconds(1)), now, 0),
            Liveness::Orphaned
        );
    }

    /// `last_signal = max(dispatched_at, newest_beat)`; a zero-call
    /// `Starting` stage is kept live by `dispatched_at` alone.
    #[test]
    fn compute_last_signal_is_the_maximum_of_the_present_signals() {
        let now = at(NOW);
        let dispatched = now - chrono::Duration::seconds(10);
        let beat = now - chrono::Duration::seconds(2);
        assert_eq!(
            compute_last_signal(Some(dispatched), None),
            Some(dispatched)
        );
        assert_eq!(compute_last_signal(None, Some(beat)), Some(beat));
        assert_eq!(
            compute_last_signal(Some(dispatched), Some(beat)),
            Some(beat)
        );
        assert_eq!(
            compute_last_signal(Some(beat), Some(dispatched)),
            Some(beat),
            "max is order-independent"
        );
        assert_eq!(compute_last_signal(None, None), None);

        let zero_call_last_signal = compute_last_signal(Some(dispatched), None);
        assert_eq!(
            classify_liveness(zero_call_last_signal, now, DEFAULT_ORPHAN_THRESHOLD_SECS),
            Liveness::Live,
            "a zero-call Starting beat remains live via dispatched_at"
        );
    }

    /// Bar: `"abc"` / `"0"` / absent threshold ⇒ 5400; positive overrides
    /// apply; whitespace is trimmed.
    #[test]
    fn orphan_threshold_parsing_defaults_and_overrides() {
        assert_eq!(orphan_threshold_secs(None), 5400);
        assert_eq!(orphan_threshold_secs(Some("")), 5400);
        assert_eq!(orphan_threshold_secs(Some("   ")), 5400);
        assert_eq!(orphan_threshold_secs(Some("abc")), 5400);
        assert_eq!(orphan_threshold_secs(Some("0")), 5400);
        assert_eq!(orphan_threshold_secs(Some("-30")), 5400);
        assert_eq!(orphan_threshold_secs(Some("not-a-number")), 5400);
        assert_eq!(orphan_threshold_secs(Some(" 600 ")), 600);
        assert_eq!(orphan_threshold_secs(Some("5401")), 5401);
    }
}
