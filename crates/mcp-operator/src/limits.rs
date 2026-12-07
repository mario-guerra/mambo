//! MAMBO-5-08 §2.5 — hard ceilings and truncation helpers.
//!
//! Every tool result is bounded by one of these ceilings and carries an
//! explicit `truncated: true` marker whenever anything was cut. No tool
//! can return an unbounded result.

/// `list_runs`: hard row ceiling (requested `limit` clamps to this).
pub const LIST_RUNS_CEILING: usize = 200;
/// `list_runs`: default row count when the caller names none.
pub const LIST_RUNS_DEFAULT: usize = 50;
/// `list_escalations`: at most this many runs are examined per call.
pub const ESCALATION_SCAN_CEILING: usize = 100;
/// `list_escalations`/`get_escalation`: defect strings kept per record.
pub const DEFECTS_CEILING: usize = 20;
/// Per-string character ceiling for defect and reason text.
pub const TEXT_CHAR_CEILING: usize = 2_000;
/// `get_evidence`: hard row ceiling (requested `limit` clamps to this).
pub const EVIDENCE_LIST_CEILING: usize = 100;
/// `get_evidence`: default row count when the caller names none.
pub const EVIDENCE_LIST_DEFAULT: usize = 50;
/// `get_evidence_record` / `get_artifact` / `get_transcript`: hard byte
/// ceiling on any single payload (requested `max_bytes` clamps to this).
pub const BYTE_CEILING: usize = 262_144;
/// `get_artifact`: default byte cap when the caller names none.
pub const ARTIFACT_BYTES_DEFAULT: usize = 65_536;
/// `get_transcript`: hard line ceiling (requested `tail_lines` clamps).
pub const TRANSCRIPT_LINE_CEILING: usize = 400;
/// `get_transcript`: default tail length when the caller names none.
pub const TRANSCRIPT_LINE_DEFAULT: usize = 200;
/// `get_costs`: ticket groups kept in the factory-wide rollup.
pub const COST_GROUPS_CEILING: usize = 50;

/// MAMBO-5-04 liveness thresholds, mirrored from the dashboard's
/// progress model (`crates/dashboard/src/progress.rs`): ten minutes of
/// durable silence is `quiet`; silence past the 75-minute stage timeout
/// is `stalled`.
pub const QUIET_AFTER_SECONDS: i64 = 600;
/// See [`QUIET_AFTER_SECONDS`].
pub const STALLED_AFTER_SECONDS: i64 = 4_500;

/// Caps `text` at `max_chars` characters (never splitting a code point).
/// Returns the bounded text and whether anything was cut.
#[must_use]
pub fn cap_chars(text: &str, max_chars: usize) -> (String, bool) {
    if text.chars().count() <= max_chars {
        return (text.to_owned(), false);
    }
    (text.chars().take(max_chars).collect(), true)
}

/// Caps `text` at `max_bytes` bytes on a character boundary. Returns the
/// bounded text and whether anything was cut.
#[must_use]
pub fn cap_bytes(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_owned(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

/// The trailing `max_lines` lines of `text` (newline-separated), plus
/// whether leading lines were cut. The kept tail is byte-identical to the
/// corresponding suffix of `text`.
#[must_use]
pub fn tail_lines(text: &str, max_lines: usize) -> (&str, bool) {
    if max_lines == 0 {
        return ("", !text.is_empty());
    }
    let mut newlines = 0usize;
    for (index, byte) in text.bytes().enumerate().rev() {
        if byte == b'\n' {
            // A trailing newline terminates a line rather than opening one.
            if index == text.len() - 1 {
                continue;
            }
            newlines += 1;
            if newlines == max_lines {
                return (&text[index + 1..], true);
            }
        }
    }
    (text, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_bytes_respects_char_boundaries() {
        let (capped, truncated) = cap_bytes("héllo", 2);
        assert_eq!(capped, "h");
        assert!(truncated);
        let (full, truncated) = cap_bytes("héllo", 64);
        assert_eq!(full, "héllo");
        assert!(!truncated);
    }

    #[test]
    fn cap_chars_counts_code_points() {
        let (capped, truncated) = cap_chars("héllo", 2);
        assert_eq!(capped, "hé");
        assert!(truncated);
    }

    #[test]
    fn tail_lines_keeps_the_exact_suffix() {
        let text = "a\nb\nc\n";
        let (tail, cut) = tail_lines(text, 2);
        assert_eq!(tail, "b\nc\n");
        assert!(cut);
        let (all, cut) = tail_lines(text, 10);
        assert_eq!(all, text);
        assert!(!cut);
    }

    #[test]
    fn tail_lines_zero_is_empty_and_marked() {
        let (tail, cut) = tail_lines("a\nb", 0);
        assert_eq!(tail, "");
        assert!(cut);
    }
}
