//! SALSA-3-22 presentation helpers — pure, display-only functions.
//!
//! Every function here is deterministic in its arguments: no clock, no
//! I/O, no database (the `source_guard` tripwires scan this file too).
//! Shortening rules follow discovery §5.3 exactly: display text only —
//! full values always travel in `title` attributes and `href` targets,
//! which are built from the original strings in the templates.

use chrono::{DateTime, Utc};

/// Queue severity class (discovery §5.2). Exhaustive over the four
/// frozen `Queue::as_str` spellings; anything else (impossible today)
/// falls back to neutral.
pub(crate) fn queue_class(queue: &str) -> &'static str {
    match queue {
        "escalated" => "queue-escalated",
        "in-flight" => "queue-in-flight",
        "awaiting-ratification" => "queue-awaiting-ratification",
        "terminal" => "queue-terminal",
        _ => "queue-neutral",
    }
}

/// Stage verdict class (ticket §2.5): pass/go green, hold amber,
/// fail/error red, report and anything else neutral. (`error` is not in
/// the frozen v0 verdict enum but the ticket names it; mapped
/// defensively.)
pub(crate) fn verdict_class(verdict: &str) -> &'static str {
    match verdict {
        "pass" | "go" => "verdict-pass",
        "hold" => "verdict-hold",
        "fail" | "error" => "verdict-fail",
        _ => "verdict-neutral",
    }
}

/// Human role for a pipeline stage name: who is doing the work and
/// which pipeline family it belongs to, so an operator can tell at a
/// glance whether the planner, builder, reviewer, or fixer is active.
/// Unknown stage names fall through to the raw name with a neutral
/// class — the dashboard never hides a stage it cannot label.
pub(crate) fn stage_role(stage_name: &str) -> (String, &'static str) {
    let (label, class) = match stage_name {
        "intake-classify" => ("Intake", "role-plan"),
        "context-snapshot" => ("Context snapshot", "role-plan"),
        "pm" => ("PM", "role-plan"),
        "prd-lint" => ("PRD lint", "role-gate"),
        "product" => ("Product gate", "role-gate"),
        "architect" => ("Planner", "role-plan"),
        "critique" => ("Critic", "role-gate"),
        "revise" => ("Planner (revise)", "role-plan"),
        "happy-gate" => ("Happy gate", "role-gate"),
        "tickets" => ("Ticketing", "role-plan"),
        "code" => ("Builder", "role-build"),
        "test" => ("Tester", "role-verify"),
        "review" => ("Reviewer", "role-verify"),
        "fix" => ("Fixer", "role-build"),
        other => return (other.to_owned(), "role-neutral"),
    };
    (label.to_owned(), class)
}

/// The execution pipeline order for the transcript page's position
/// strip. `None` for stages outside the execution pipeline (planning
/// stages have no persisted transcripts today).
pub(crate) fn execution_pipeline_position(stage_name: &str) -> Option<usize> {
    ["code", "test", "review", "fix"]
        .iter()
        .position(|stage| *stage == stage_name)
}

/// Display shortening for request ids: the first 8 characters, only
/// when the value is longer than 8 chars and those 8 are ASCII hex
/// digits (case-insensitive). The byte check guarantees the slice is
/// char-boundary-safe; any other value — malformed, short, non-ASCII —
/// is returned unchanged.
pub(crate) fn short_request_id(id: &str) -> String {
    let bytes = id.as_bytes();
    if bytes.len() > 8 && bytes[..8].iter().all(u8::is_ascii_hexdigit) {
        id[..8].to_owned()
    } else {
        id.to_owned()
    }
}

/// Ticket path display: the file stem (`SALSA-3-19-dashboard` for
/// `docs/tickets/phase-3/SALSA-3-19-dashboard.md`) when non-empty,
/// otherwise the original value unchanged.
pub(crate) fn ticket_stem(path: &str) -> String {
    match std::path::Path::new(path).file_stem() {
        Some(stem) if !stem.is_empty() => stem.to_string_lossy().into_owned(),
        _ => path.to_owned(),
    }
}

/// Schema-aware artifact display (discovery §5.3): returns
/// `(display, full)`. Shortens to `sha256:` + first 12 hex **only**
/// complete validated `sha256:<64 lowercase hex>` values from
/// `evidence-envelope.v1`/`v2` stage events. v0 artifacts — including
/// digest-shaped v0 text — plus malformed digests, uppercase hex, and
/// free text are preserved unchanged; no `sha256:` prefix is ever
/// fabricated.
pub(crate) fn artifact_display(value: &str, schema_version: &str) -> (String, String) {
    let versioned = matches!(
        schema_version,
        "evidence-envelope.v1" | "evidence-envelope.v2"
    );
    if versioned && is_valid_digest(value) {
        // "sha256:" (7) + 12 hex = 19 ASCII bytes, boundary-safe.
        (value[..19].to_owned(), value.to_owned())
    } else {
        (value.to_owned(), value.to_owned())
    }
}

/// Whether a path parameter is a well-formed artifact digest
/// (`sha256:` + exactly 64 lowercase hex), checked before any lookup.
pub(crate) fn is_valid_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Link target for an artifact value: `/artifacts/<digest>` only for
/// well-formed digests (any schema version — the route itself 404s when
/// the store has no such row); free text and malformed digests get none.
pub(crate) fn artifact_href(value: &str) -> Option<String> {
    is_valid_digest(value).then(|| format!("/artifacts/{value}"))
}

/// Deterministic relative age from explicit `(now, instant)` only
/// (discovery §5.4). Floor semantics; future instants and sub-second
/// elapsed render as `just now`. Never reads the clock.
pub(crate) fn relative_age(now: DateTime<Utc>, instant: DateTime<Utc>) -> String {
    let seconds = now.signed_duration_since(instant).num_seconds();
    if seconds < 1 {
        "just now".to_owned()
    } else if seconds < 60 {
        format!("{seconds}s ago")
    } else if seconds < 3600 {
        format!("{}m ago", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h ago", seconds / 3600)
    } else {
        format!("{}d ago", seconds / 86_400)
    }
}

/// Compact duration for live-progress notes (MAMBO-5-04): floor
/// semantics, no `ago` suffix (`45s`, `5m`, `1h 15m`). Negative input
/// clamps to `0s`. Never reads the clock.
pub(crate) fn duration_short(seconds: i64) -> String {
    let seconds = seconds.max(0);
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else {
        let minutes = (seconds % 3600) / 60;
        if minutes == 0 {
            format!("{}h", seconds / 3600)
        } else {
            format!("{}h {minutes}m", seconds / 3600)
        }
    }
}

/// Money display (discovery §5.6): `$` + grouped integer part + exactly
/// two decimals (`$1.57`, `$1,234.50`); negative values as `-$0.12`.
pub(crate) fn format_usd(cost_usd: f64) -> String {
    let formatted = format!("{:.2}", cost_usd.abs());
    let (int_part, frac) = formatted
        .split_once('.')
        .unwrap_or((formatted.as_str(), "00"));
    let grouped = group_digits(int_part);
    if cost_usd < 0.0 {
        format!("-${grouped}.{frac}")
    } else {
        format!("${grouped}.{frac}")
    }
}

/// Locale-plain integer grouping (`409,990`) via digit chunking —
/// standard library only, no locale dependency.
pub(crate) fn group_i64(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let grouped = group_digits(&digits);
    if n < 0 {
        format!("-{grouped}")
    } else {
        grouped
    }
}

fn group_digits(digits: &str) -> String {
    let bytes = digits.as_bytes();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, byte) in bytes.iter().enumerate() {
        if index > 0 && (bytes.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(char::from(*byte));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn queue_class_maps_every_frozen_queue_value() {
        assert_eq!(queue_class("escalated"), "queue-escalated");
        assert_eq!(queue_class("in-flight"), "queue-in-flight");
        assert_eq!(
            queue_class("awaiting-ratification"),
            "queue-awaiting-ratification"
        );
        assert_eq!(queue_class("terminal"), "queue-terminal");
        assert_eq!(queue_class("bogus"), "queue-neutral");
    }

    #[test]
    fn verdict_class_follows_the_ticket_mapping() {
        assert_eq!(verdict_class("pass"), "verdict-pass");
        assert_eq!(verdict_class("go"), "verdict-pass");
        assert_eq!(verdict_class("hold"), "verdict-hold");
        assert_eq!(verdict_class("fail"), "verdict-fail");
        assert_eq!(verdict_class("error"), "verdict-fail");
        assert_eq!(verdict_class("report"), "verdict-neutral");
        assert_eq!(verdict_class("anything-else"), "verdict-neutral");
    }

    #[test]
    fn short_request_id_shortens_only_hex_prefixed_values() {
        assert_eq!(
            short_request_id("0193c9e4-7f3a-7000-8000-0123456789ab"),
            "0193c9e4"
        );
        // Uppercase hex is still hex (case-insensitive rule).
        assert_eq!(
            short_request_id("ABCDEF01-dead-beef-8000-0123456789ab"),
            "ABCDEF01"
        );
        // Non-hex prefix: unchanged.
        assert_eq!(
            short_request_id("weird/id?x=1 y#frag"),
            "weird/id?x=1 y#frag"
        );
        // Exactly 8 chars: unchanged (nothing to shorten).
        assert_eq!(short_request_id("0193c9e4"), "0193c9e4");
        // Shorter than 8: unchanged.
        assert_eq!(short_request_id("abc"), "abc");
        assert_eq!(short_request_id(""), "");
        // Non-ASCII input: unchanged, and never sliced (no panic).
        assert_eq!(short_request_id("ключключключ"), "ключключключ");
    }

    #[test]
    fn ticket_stem_takes_the_file_stem_and_falls_back_to_the_original() {
        assert_eq!(
            ticket_stem("docs/tickets/phase-3/SALSA-3-19-dashboard.md"),
            "SALSA-3-19-dashboard"
        );
        assert_eq!(ticket_stem("unknown"), "unknown");
        assert_eq!(ticket_stem("name.tar.gz"), "name.tar");
        assert_eq!(ticket_stem(""), "");
        // A hostile value without slash or dot is returned verbatim
        // (escaping is the template's job); with separators, plain
        // `Path::file_stem` semantics apply.
        assert_eq!(ticket_stem("<script>alert(1)"), "<script>alert(1)");
        assert_eq!(ticket_stem("<script>alert(1)</script>"), "script>");
    }

    #[test]
    fn artifact_display_shortens_only_validated_v1_v2_digests() {
        let digest = format!("sha256:{}", "a".repeat(64));
        // v1/v2: shortened to sha256: + 12 hex, full value preserved.
        for version in ["evidence-envelope.v1", "evidence-envelope.v2"] {
            let (display, full) = artifact_display(&digest, version);
            assert_eq!(display, format!("sha256:{}", "a".repeat(12)));
            assert_eq!(full, digest);
        }
        // v0: digest-shaped text is legacy free text — never shortened.
        let (display, full) = artifact_display(&digest, "evidence-envelope.v0");
        assert_eq!(display, digest);
        assert_eq!(full, digest);
    }

    #[test]
    fn artifact_display_preserves_malformed_and_free_text_values() {
        for value in [
            "plan converged after 2 iterations",   // free text
            "sha256:tooshort",                     // malformed digest
            &format!("sha256:{}", "a".repeat(63)), // 63 hex
            &format!("sha256:{}", "A".repeat(64)), // uppercase hex
            &format!("md5:{}", "a".repeat(64)),    // wrong prefix
            &"a".repeat(64),                       // bare hex, no prefix
        ] {
            let (display, full) = artifact_display(value, "evidence-envelope.v2");
            assert_eq!(display, value, "must render unchanged: {value}");
            assert_eq!(full, value);
        }
    }

    #[test]
    fn artifact_href_links_only_well_formed_digests() {
        let digest = format!("sha256:{}", "a".repeat(64));
        assert_eq!(
            artifact_href(&digest).as_deref(),
            Some(format!("/artifacts/{digest}").as_str())
        );
        for value in [
            "plan converged after 2 iterations",
            "sha256:tooshort",
            &format!("sha256:{}", "A".repeat(64)),
            &"a".repeat(64),
            "",
        ] {
            assert_eq!(artifact_href(value), None, "must not link: {value}");
        }
    }

    fn at(epoch: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(epoch, 0).unwrap()
    }

    #[test]
    fn relative_age_is_exact_at_every_specified_boundary() {
        let now = at(1_000_000);
        assert_eq!(relative_age(now, at(1_000_000 - 59)), "59s ago");
        assert_eq!(relative_age(now, at(1_000_000 - 60)), "1m ago");
        assert_eq!(relative_age(now, at(1_000_000 - 3599)), "59m ago");
        assert_eq!(relative_age(now, at(1_000_000 - 3600)), "1h ago");
        assert_eq!(relative_age(now, at(1_000_000 - 86_399)), "23h ago");
        assert_eq!(relative_age(now, at(1_000_000 - 86_400)), "1d ago");
        assert_eq!(relative_age(now, at(1_000_000 - 1)), "1s ago");
        assert_eq!(relative_age(now, at(1_000_000 - 259_200)), "3d ago");
    }

    #[test]
    fn relative_age_renders_future_and_sub_second_as_just_now() {
        let now = at(1_000_000);
        // Same instant (zero elapsed).
        assert_eq!(relative_age(now, now), "just now");
        // Sub-second positive elapsed.
        let sub_second = Utc.timestamp_opt(999_999, 500_000_000).unwrap();
        assert_eq!(relative_age(now, sub_second), "just now");
        // Future instant (clock skew).
        assert_eq!(relative_age(now, at(1_000_100)), "just now");
    }

    #[test]
    fn format_usd_groups_and_pads_two_decimals() {
        assert_eq!(format_usd(1.57), "$1.57");
        assert_eq!(format_usd(0.0), "$0.00");
        assert_eq!(format_usd(1234.5), "$1,234.50");
        assert_eq!(format_usd(1_000_000.0), "$1,000,000.00");
        assert_eq!(format_usd(-0.12), "-$0.12");
    }

    #[test]
    fn stage_role_labels_every_pipeline_stage_and_passes_unknowns_through() {
        assert_eq!(stage_role("code"), ("Builder".to_owned(), "role-build"));
        assert_eq!(stage_role("review"), ("Reviewer".to_owned(), "role-verify"));
        assert_eq!(stage_role("fix"), ("Fixer".to_owned(), "role-build"));
        assert_eq!(stage_role("test"), ("Tester".to_owned(), "role-verify"));
        assert_eq!(stage_role("architect"), ("Planner".to_owned(), "role-plan"));
        assert_eq!(stage_role("critique"), ("Critic".to_owned(), "role-gate"));
        // Unknown stages keep their raw name — never hidden or mislabeled.
        assert_eq!(stage_role("stage"), ("stage".to_owned(), "role-neutral"));
    }

    #[test]
    fn execution_pipeline_position_orders_execution_stages_only() {
        assert_eq!(execution_pipeline_position("code"), Some(0));
        assert_eq!(execution_pipeline_position("test"), Some(1));
        assert_eq!(execution_pipeline_position("review"), Some(2));
        assert_eq!(execution_pipeline_position("fix"), Some(3));
        assert_eq!(execution_pipeline_position("architect"), None);
        assert_eq!(execution_pipeline_position("stage"), None);
    }

    #[test]
    fn group_i64_inserts_locale_plain_thousands_separators() {
        assert_eq!(group_i64(0), "0");
        assert_eq!(group_i64(999), "999");
        assert_eq!(group_i64(1000), "1,000");
        assert_eq!(group_i64(409_990), "409,990");
        assert_eq!(group_i64(1_234_567), "1,234,567");
        assert_eq!(group_i64(-1_234_567), "-1,234,567");
        assert_eq!(group_i64(i64::MIN), "-9,223,372,036,854,775,808");
    }
}
