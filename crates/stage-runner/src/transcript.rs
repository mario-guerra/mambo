//! SALSA-3-42 — live agent transcript tail: streamed, redacted, bounded.
//!
//! While a probabilistic stage runs, the workload supervisor already holds
//! the agent's stdout pipe; this module tees that pipe. The raw bytes are
//! still returned whole and untouched (the evidence-path workload
//! transcript is byte-identical to the pre-tail behavior), while redacted
//! line chunks stream into an append-only [`TranscriptSink`] at a bounded
//! cadence (flush on [`FLUSH_LINES`] lines or [`FLUSH_INTERVAL`] of
//! pending age, whichever comes first).
//!
//! Three invariants, in priority order:
//! 1. **Non-fatal**: any sink failure degrades capture only — it is
//!    recorded for a span event and the stage proceeds exactly as before.
//! 2. **Redacted**: every chunk passes exact-value credential scrubbing
//!    (facade token, `*_API_KEY`/`*_TOKEN`/password environment values)
//!    plus `Bearer <...>` masking BEFORE it leaves the process.
//! 3. **Bounded**: per-stage persistence stops at [`TRANSCRIPT_CAP_BYTES`]
//!    with one terminal [`TRUNCATION_MARKER`] chunk; the agent and the
//!    final evidence transcript are unaffected.
//!
//! The transcript is observability, never evidence (ADR-0002 posture): no
//! hash linkage, prunable, and absent entirely when no store is wired.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use regex::Regex;

use crate::adapters::StageIdentityValues;

/// Per-stage persisted-transcript cap (ticket §2.4): 8 MiB of redacted
/// chunk content, after which one truncation marker lands and persistence
/// stops for the rest of the stage.
pub const TRANSCRIPT_CAP_BYTES: usize = 8 * 1024 * 1024;

/// Flush the pending chunk once this many lines accumulate. Discovery
/// constant: both pinned harnesses narrate one JSONL event per line at a
/// few lines per model call, so 32 lines groups roughly one call's
/// narration per chunk without holding output back noticeably.
pub const FLUSH_LINES: usize = 32;

/// Flush the pending chunk once its oldest line is this old, so a slow
/// trickle still becomes visible promptly. Discovery constant: well under
/// the dashboard's refresh cadence, well above per-line write chatter.
pub const FLUSH_INTERVAL: Duration = Duration::from_secs(2);

/// The one terminal chunk written when [`TRANSCRIPT_CAP_BYTES`] is hit.
pub const TRUNCATION_MARKER: &str = "[transcript truncated: 8 MiB per-stage cap reached; the stage and its \
     final workload transcript are unaffected]";

/// What every scrubbed credential byte sequence is replaced with.
pub const REDACTION_MASK: &str = "[REDACTED]";

/// Append-only destination for redacted transcript chunks. `seq` is the
/// caller's strictly monotonic per-stage sequence starting at 0. Errors
/// are strings because no caller may ever act on them beyond degrading
/// capture and surfacing a span event.
pub trait TranscriptSink: Send {
    /// Persist one redacted chunk.
    ///
    /// # Errors
    ///
    /// Any persistence failure; the tail stops persisting and the stage
    /// is never affected.
    fn append(&mut self, seq: i64, content: &str) -> Result<(), String>;
}

/// Opens a per-stage-attempt transcript sink. `None` disables capture for
/// the stage (never an error): a store that cannot open degrades to the
/// pre-SALSA-3-42 behavior.
pub trait TranscriptStore {
    fn open(&mut self, identity: &StageIdentityValues) -> Option<Box<dyn TranscriptSink>>;
}

/// The no-capture store: deterministic stages, tests, and deployments
/// without a transcript database all behave bit-identically to the
/// pre-transcript runner.
pub struct NoTranscripts;

impl TranscriptStore for NoTranscripts {
    fn open(&mut self, _identity: &StageIdentityValues) -> Option<Box<dyn TranscriptSink>> {
        None
    }
}

/// Exact-value credential scrubbing plus `Bearer <...>` masking, applied
/// to every line BEFORE it is buffered for persistence (ticket §2.3, the
/// SALSA-3-31 capture posture).
pub struct TranscriptRedactor {
    /// Longest-first so an overlapping shorter secret never leaves a
    /// recognizable remainder of a longer one.
    secrets: Vec<String>,
    bearer: Regex,
}

impl TranscriptRedactor {
    /// Builds a redactor over the exact secret values given. Empty values
    /// are dropped (replacing the empty string would corrupt every line).
    #[must_use]
    pub fn new(mut secrets: Vec<String>) -> Self {
        secrets.retain(|secret| !secret.is_empty());
        secrets.sort_unstable();
        secrets.dedup();
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        Self {
            secrets,
            bearer: Regex::new(r"Bearer\s+[A-Za-z0-9\-._~+/=]+").expect("static pattern compiles"),
        }
    }

    /// Every credential the runner knows for this stage: the facade token
    /// plus each stage-environment value whose key names a credential
    /// class (`*_API_KEY`, `*_TOKEN`, or any `PASSWORD`-bearing key).
    #[must_use]
    pub fn for_stage(
        environment: &BTreeMap<OsString, OsString>,
        facade_token: Option<&str>,
    ) -> Self {
        let mut secrets: Vec<String> = environment
            .iter()
            .filter_map(|(key, value)| {
                let key = key.to_string_lossy().to_ascii_uppercase();
                let sensitive = key.ends_with("_API_KEY")
                    || key.ends_with("_TOKEN")
                    || key.contains("PASSWORD");
                sensitive.then(|| value.to_string_lossy().into_owned())
            })
            .collect();
        if let Some(token) = facade_token {
            secrets.push(token.to_owned());
        }
        Self::new(secrets)
    }

    /// Scrubs one line: exact secret values first (longest first), then
    /// `Bearer` credentials by pattern. The mask itself can never
    /// re-match the pattern (`[` is outside the token character class).
    #[must_use]
    pub fn redact(&self, line: &str) -> String {
        let mut scrubbed = line.to_owned();
        for secret in &self.secrets {
            scrubbed = scrubbed.replace(secret.as_str(), REDACTION_MASK);
        }
        self.bearer
            .replace_all(&scrubbed, format!("Bearer {REDACTION_MASK}"))
            .into_owned()
    }
}

/// Everything the drain needs to tail one stage attempt: the per-stage
/// sink, the redactor, and the shared degradation slot the runner reads
/// after the workload to surface a span event. Cloning shares the same
/// state, so multiple pipes (stdout and stderr) interleave through one
/// seq sequence under one byte budget — the Codex harness writes its
/// activity log to stderr, so stderr capture is what makes review-stage
/// transcripts visible at all (gap #95).
#[derive(Clone)]
pub struct TranscriptTail {
    state: Arc<Mutex<TailState>>,
    degradation: Arc<Mutex<Option<String>>>,
}

impl TranscriptTail {
    #[must_use]
    pub fn new(sink: Box<dyn TranscriptSink>, redactor: TranscriptRedactor) -> Self {
        let degradation = Arc::new(Mutex::new(None));
        Self {
            state: Arc::new(Mutex::new(TailState {
                sink,
                redactor,
                degradation: degradation.clone(),
                seq: 0,
                pending: Vec::new(),
                pending_bytes: 0,
                pending_since: None,
                persisted_bytes: 0,
                stopped: false,
            })),
            degradation,
        }
    }

    /// The shared degradation slot: `Some(detail)` after the first sink
    /// failure. The runner keeps a clone and surfaces it as a span event
    /// once the workload has been observed — never as a stage failure.
    #[must_use]
    pub fn degradation(&self) -> Arc<Mutex<Option<String>>> {
        self.degradation.clone()
    }

    /// Appends one multi-line block as its own chunk row (MAMBO-6-01, the
    /// planning-plane gateway tee): every line passes the exact redaction
    /// and per-stage byte budget a streamed line passes, and the block is
    /// flushed immediately — so a gateway request and its response land as
    /// separate rows in monotonic `seq` order. Any pending streamed lines
    /// are flushed first so blocks never interleave with them. All the
    /// streaming invariants hold: sink failures latch the degradation slot
    /// and never propagate, and the cap writes one terminal truncation
    /// marker.
    pub fn append_block(&self, block: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.flush();
            for line in block.lines() {
                state.push_line(line.as_bytes());
            }
            state.flush();
        }
    }
}

/// The mutable tail: pending redacted lines, cadence bookkeeping, the
/// persisted-byte budget, and the stopped latch (set by the first sink
/// error or by cap truncation — persistence never resumes within a stage).
struct TailState {
    sink: Box<dyn TranscriptSink>,
    redactor: TranscriptRedactor,
    degradation: Arc<Mutex<Option<String>>>,
    seq: i64,
    pending: Vec<String>,
    pending_bytes: usize,
    pending_since: Option<Instant>,
    persisted_bytes: usize,
    stopped: bool,
}

impl TailState {
    fn push_line(&mut self, raw: &[u8]) {
        if self.stopped {
            return;
        }
        let text = String::from_utf8_lossy(raw);
        let trimmed = text.trim_end_matches(['\r', '\n']);
        if is_ephemeral_telemetry_line(trimmed) {
            return;
        }
        let line = self.redactor.redact(trimmed);
        // Count the joining newline so the budget bounds the stored bytes.
        let line_bytes = line.len() + 1;
        if self.persisted_bytes + self.pending_bytes + line_bytes > TRANSCRIPT_CAP_BYTES {
            self.flush();
            if !self.stopped {
                self.append(TRUNCATION_MARKER);
            }
            self.stopped = true;
            return;
        }
        self.pending_bytes += line_bytes;
        self.pending.push(line);
        if self.pending_since.is_none() {
            self.pending_since = Some(Instant::now());
        }
        if self.pending.len() >= FLUSH_LINES {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if self.stopped || self.pending.is_empty() {
            return;
        }
        let content = self.pending.join("\n");
        let bytes = std::mem::take(&mut self.pending_bytes);
        self.pending.clear();
        self.pending_since = None;
        self.append(&content);
        self.persisted_bytes += bytes;
    }

    /// One sink write. The first failure latches `stopped` and records
    /// the degradation detail; it never propagates.
    fn append(&mut self, content: &str) {
        let seq = self.seq;
        match self.sink.append(seq, content) {
            Ok(()) => self.seq += 1,
            Err(detail) => {
                self.stopped = true;
                if let Ok(mut slot) = self.degradation.lock() {
                    slot.get_or_insert_with(|| {
                        format!("transcript chunk {seq} write failed: {detail}")
                    });
                }
            }
        }
    }

    fn flush_if_stale(&mut self) {
        if self
            .pending_since
            .is_some_and(|since| since.elapsed() >= FLUSH_INTERVAL)
        {
            self.flush();
        }
    }
}

/// Returns `true` for high-frequency per-token telemetry ticks (such as
/// Claude Code's `{"type":"system","subtype":"thinking_tokens",...}` lines)
/// that add no operator signal and otherwise exhaust the 8 MiB per-stage
/// observability cap during long coding sessions. The raw evidence stdout
/// pipe is untouched; only the `stage_transcripts` observability tail skips
/// these lines.
fn is_ephemeral_telemetry_line(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return false;
    }
    let has_system =
        trimmed.contains("\"type\":\"system\"") || trimmed.contains("\"type\": \"system\"");
    let has_thinking_tokens = trimmed.contains("\"subtype\":\"thinking_tokens\"")
        || trimmed.contains("\"subtype\": \"thinking_tokens\"");
    has_system && has_thinking_tokens
}

/// Drains `source` to completion on a helper thread, returning the raw
/// bytes exactly as read — the evidence-path workload transcript is this
/// value and is never redacted, capped, or otherwise touched. When `tail`
/// is present, each line is additionally redacted and streamed into the
/// sink at the bounded cadence; a companion ticker thread honors
/// [`FLUSH_INTERVAL`] even while the agent is silent. Tail failures only
/// ever latch the degradation slot.
pub fn drain_with_tail(
    source: impl Read + Send + 'static,
    tail: Option<TranscriptTail>,
) -> JoinHandle<Vec<u8>> {
    let Some(tail) = tail else {
        return std::thread::spawn(move || {
            let mut source = source;
            let mut buffer = Vec::new();
            let _ = source.read_to_end(&mut buffer);
            buffer
        });
    };
    let state = tail.state;
    let done = Arc::new(AtomicBool::new(false));
    let ticker_state = state.clone();
    let ticker_done = done.clone();
    // The ticker exits within one poll of EOF; it is deliberately not
    // joined (same posture as the drain threads at a deadline kill).
    std::thread::spawn(move || {
        while !ticker_done.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(200));
            if let Ok(mut state) = ticker_state.lock() {
                state.flush_if_stale();
            }
        }
    });
    std::thread::spawn(move || {
        let mut reader = BufReader::new(source);
        let mut buffer = Vec::new();
        loop {
            let line_start = buffer.len();
            match std::io::BufRead::read_until(&mut reader, b'\n', &mut buffer) {
                Ok(0) => break,
                Ok(_) => {
                    if let Ok(mut state) = state.lock() {
                        state.push_line(&buffer[line_start..]);
                    }
                }
                Err(_) => break,
            }
        }
        // Flush pending lines at this stream's EOF, but do NOT latch
        // `stopped`: a cloned tail may still be draining the sibling pipe
        // (stdout EOF must not silence stderr capture). The latch remains
        // reserved for sink failure and cap truncation.
        if let Ok(mut state) = state.lock() {
            state.flush();
        }
        done.store(true, Ordering::Relaxed);
        buffer
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recording sink shared with the test body; optionally fails every
    /// append to exercise the degradation latch.
    #[derive(Clone, Default)]
    struct Recorder {
        chunks: Arc<Mutex<Vec<(i64, String)>>>,
        fail: bool,
    }

    impl TranscriptSink for Recorder {
        fn append(&mut self, seq: i64, content: &str) -> Result<(), String> {
            if self.fail {
                return Err("sink unavailable".to_owned());
            }
            self.chunks
                .lock()
                .expect("test sink lock")
                .push((seq, content.to_owned()));
            Ok(())
        }
    }

    fn tail_through(input: &[u8], sink: Recorder, redactor: TranscriptRedactor) -> Vec<u8> {
        let tail = TranscriptTail::new(Box::new(sink), redactor);
        drain_with_tail(std::io::Cursor::new(input.to_vec()), Some(tail))
            .join()
            .expect("drain thread completes")
    }

    fn chunks_of(recorder: &Recorder) -> Vec<(i64, String)> {
        recorder.chunks.lock().expect("test sink lock").clone()
    }

    /// AC2 — every credential class known to the runner is scrubbed
    /// before persistence: the facade token, a `*_API_KEY` value, a
    /// `*_TOKEN` value, a password environment value, and a `Bearer`
    /// credential never embedded in the environment at all.
    #[test]
    fn redaction_scrubs_every_credential_class_before_persistence() {
        let environment = BTreeMap::from([
            (
                OsString::from("MAMBO_PROVIDER_API_KEY"),
                OsString::from("sk-live-apikey-123456"),
            ),
            (
                OsString::from("ANTHROPIC_AUTH_TOKEN"),
                OsString::from("tok-anthropic-abcdef"),
            ),
            (
                OsString::from("FACTORY_DB_PASSWORD"),
                OsString::from("hunter2-postgres"),
            ),
            (
                OsString::from("MAMBO_STAGE_NAME"),
                OsString::from("code"), // not a credential key: must survive
            ),
        ]);
        let redactor = TranscriptRedactor::for_stage(&environment, Some("facade-token-xyz987"));
        let sink = Recorder::default();
        let input = concat!(
            "using key sk-live-apikey-123456 for provider\n",
            "auth tok-anthropic-abcdef accepted\n",
            "psql://user:hunter2-postgres@db connected\n",
            "lease facade-token-xyz987 registered for stage code\n",
            // Fake fixture exercising the redactor under test.
            "curl -H 'Authorization: Bearer never-in-the-environment'\n", // gitleaks:allow
        );
        let raw = tail_through(input.as_bytes(), sink.clone(), redactor);
        // The evidence path keeps the raw bytes untouched.
        assert_eq!(raw, input.as_bytes());
        let chunks = chunks_of(&sink);
        assert!(!chunks.is_empty(), "the tail persisted at least one chunk");
        for secret in [
            "sk-live-apikey-123456",
            "tok-anthropic-abcdef",
            "hunter2-postgres",
            "facade-token-xyz987",
            "never-in-the-environment",
        ] {
            assert!(
                chunks.iter().all(|(_, content)| !content.contains(secret)),
                "credential {secret:?} must not survive into any persisted chunk"
            );
        }
        let joined: String = chunks
            .iter()
            .map(|(_, content)| content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("Bearer [REDACTED]"), "Bearer value masked");
        assert!(
            joined.contains("for stage code"),
            "non-credential environment values are not scrubbed"
        );
        assert_eq!(
            joined.matches(REDACTION_MASK).count(),
            5,
            "each credential occurrence masked exactly once"
        );
    }

    /// Chunks flush on the line threshold with strictly monotonic `seq`
    /// from 0, and the final partial chunk flushes at EOF.
    #[test]
    fn flushes_on_the_line_threshold_with_monotonic_seq() {
        let sink = Recorder::default();
        let lines = FLUSH_LINES * 2 + 3;
        let input: String = (0..lines).map(|i| format!("line-{i}\n")).collect();
        let raw = tail_through(
            input.as_bytes(),
            sink.clone(),
            TranscriptRedactor::new(Vec::new()),
        );
        assert_eq!(raw, input.as_bytes());
        let chunks = chunks_of(&sink);
        assert_eq!(chunks.len(), 3, "two full chunks plus the EOF remainder");
        let seqs: Vec<i64> = chunks.iter().map(|(seq, _)| *seq).collect();
        assert_eq!(seqs, vec![0, 1, 2], "monotonic from zero, no gaps");
        assert_eq!(chunks[0].1.lines().count(), FLUSH_LINES);
        assert_eq!(chunks[2].1.lines().count(), 3);
        let replayed: Vec<String> = chunks
            .iter()
            .flat_map(|(_, content)| content.lines().map(str::to_owned))
            .collect();
        let expected: Vec<String> = (0..lines).map(|i| format!("line-{i}")).collect();
        assert_eq!(replayed, expected, "chunk order replays the stream order");
    }

    /// A pending partial chunk flushes on [`FLUSH_INTERVAL`] age even
    /// though the line threshold was never reached (the ticker thread),
    /// so a silent agent's last burst still becomes visible.
    #[test]
    fn flushes_a_stale_pending_chunk_without_reaching_the_line_threshold() {
        struct SlowThenHang<R: Read> {
            inner: R,
            hang: Arc<Mutex<()>>,
        }
        impl<R: Read> Read for SlowThenHang<R> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let read = self.inner.read(buf)?;
                if read == 0 {
                    // Simulate a silent-but-alive agent long enough for
                    // the interval flush, then EOF.
                    let _hold = self.hang.lock().expect("test hang lock");
                }
                Ok(read)
            }
        }
        let sink = Recorder::default();
        let hang = Arc::new(Mutex::new(()));
        let hold = hang.lock().expect("test hang lock");
        let tail = TranscriptTail::new(Box::new(sink.clone()), TranscriptRedactor::new(Vec::new()));
        let handle = drain_with_tail(
            SlowThenHang {
                inner: std::io::Cursor::new(b"only-two\nlines\n".to_vec()),
                hang: hang.clone(),
            },
            Some(tail),
        );
        // Wait for the ticker to flush the stale pending chunk while the
        // source is still open (bounded poll, no fixed sleep).
        let deadline = Instant::now() + Duration::from_secs(10);
        while chunks_of(&sink).is_empty() {
            assert!(
                Instant::now() < deadline,
                "the interval flush must land while the pipe is still open"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(hold);
        let raw = handle.join().expect("drain thread completes");
        assert_eq!(raw, b"only-two\nlines\n");
        assert_eq!(chunks_of(&sink).len(), 1, "one interval-flushed chunk");
        assert_eq!(chunks_of(&sink)[0].1, "only-two\nlines");
    }

    /// AC3 boundary — persistence stops at [`TRANSCRIPT_CAP_BYTES`] with
    /// the truncation marker as the final chunk, while the raw drain
    /// returns every byte.
    #[test]
    fn overflow_writes_one_terminal_truncation_marker_and_stops() {
        let sink = Recorder::default();
        let line = format!("{}\n", "x".repeat(1023)); // 1 KiB per line
        let lines = TRANSCRIPT_CAP_BYTES / 1024 + 64; // comfortably past the cap
        let input: Vec<u8> = line.as_bytes().repeat(lines);
        let raw = tail_through(&input, sink.clone(), TranscriptRedactor::new(Vec::new()));
        assert_eq!(raw, input, "the raw drain is never truncated");
        let chunks = chunks_of(&sink);
        let (last_seq, last_content) = chunks.last().expect("chunks were persisted");
        assert_eq!(
            last_content, TRUNCATION_MARKER,
            "the final chunk is the truncation marker"
        );
        assert_eq!(
            *last_seq,
            i64::try_from(chunks.len()).expect("small") - 1,
            "the marker continues the monotonic sequence"
        );
        assert_eq!(
            chunks
                .iter()
                .filter(|(_, content)| content == TRUNCATION_MARKER)
                .count(),
            1,
            "exactly one marker"
        );
        let persisted: usize = chunks
            .iter()
            .take(chunks.len() - 1)
            .map(|(_, content)| content.len() + 1)
            .sum();
        assert!(
            persisted <= TRANSCRIPT_CAP_BYTES,
            "persisted content respects the cap ({persisted} bytes)"
        );
        assert!(
            persisted > TRANSCRIPT_CAP_BYTES - 2048,
            "truncation happened at the cap, not early ({persisted} bytes)"
        );
    }

    /// AC4 at the module level — a sink that fails every write latches
    /// the degradation slot once and the raw drain still returns every
    /// byte; nothing panics, nothing propagates.
    #[test]
    fn sink_failure_latches_degradation_and_never_touches_the_raw_bytes() {
        let sink = Recorder {
            fail: true,
            ..Recorder::default()
        };
        let tail = TranscriptTail::new(
            Box::new(sink.clone()),
            TranscriptRedactor::new(vec!["secret".to_owned()]),
        );
        let degradation = tail.degradation();
        let input: String = (0..FLUSH_LINES * 3)
            .map(|i| format!("line-{i}\n"))
            .collect();
        let raw = drain_with_tail(std::io::Cursor::new(input.clone().into_bytes()), Some(tail))
            .join()
            .expect("drain thread completes");
        assert_eq!(raw, input.as_bytes(), "evidence-path bytes are identical");
        assert!(chunks_of(&sink).is_empty(), "nothing was persisted");
        let detail = degradation
            .lock()
            .expect("degradation lock")
            .clone()
            .expect("the first failure latched the slot");
        assert!(
            detail.contains("transcript chunk 0 write failed"),
            "the detail names the failed chunk: {detail}"
        );
    }

    /// Without a tail, the drain is exactly the legacy read-to-end.
    #[test]
    fn no_tail_drains_raw_bytes_only() {
        let raw = drain_with_tail(std::io::Cursor::new(b"a\nb".to_vec()), None)
            .join()
            .expect("drain thread completes");
        assert_eq!(raw, b"a\nb");
    }

    /// The redactor scrubs longest-first so an overlapping shorter secret
    /// never exposes a recognizable remainder, and empty secrets are
    /// dropped rather than corrupting every line.
    #[test]
    fn redactor_scrubs_longest_first_and_ignores_empty_secrets() {
        let redactor = TranscriptRedactor::new(vec![
            "token".to_owned(),
            "token-with-suffix".to_owned(),
            String::new(),
        ]);
        assert_eq!(
            redactor.redact("x token-with-suffix y token z"),
            format!("x {REDACTION_MASK} y {REDACTION_MASK} z")
        );
        assert_eq!(redactor.redact("clean line"), "clean line");
    }

    /// The `Bearer` mask never re-matches its own output and tolerates
    /// multiple credentials on one line.
    #[test]
    fn bearer_masking_handles_multiple_credentials_per_line() {
        let redactor = TranscriptRedactor::new(Vec::new());
        assert_eq!(
            redactor.redact("Authorization: Bearer abc.DEF-123 and Bearer zz=="),
            format!("Authorization: Bearer {REDACTION_MASK} and Bearer {REDACTION_MASK}")
        );
        let once = redactor.redact("Bearer tok");
        assert_eq!(redactor.redact(&once), once, "idempotent on masked text");
    }

    /// Gap #95 — two pipes (stdout and stderr) draining through clones of
    /// one tail interleave into a single monotonic seq sequence, and the
    /// first stream's EOF does not silence the still-open sibling.
    #[test]
    fn cloned_tail_interleaves_two_streams_without_eof_silencing() {
        let sink = Recorder::default();
        let tail = TranscriptTail::new(Box::new(sink.clone()), TranscriptRedactor::new(Vec::new()));
        let stderr_tail = tail.clone();
        // stdout closes immediately (the Codex harness is near-silent on
        // stdout); stderr delivers its lines only after that EOF.
        let out = drain_with_tail(std::io::Cursor::new(b"out-line\n".to_vec()), Some(tail));
        out.join().expect("stdout drain completes");
        let err_input: String = (0..3).map(|i| format!("err-line-{i}\n")).collect();
        let err = drain_with_tail(
            std::io::Cursor::new(err_input.into_bytes()),
            Some(stderr_tail),
        );
        err.join().expect("stderr drain completes");
        let chunks = chunks_of(&sink);
        let seqs: Vec<i64> = chunks.iter().map(|(seq, _)| *seq).collect();
        assert_eq!(
            seqs,
            (0..seqs.len() as i64).collect::<Vec<_>>(),
            "one monotonic seq sequence across both streams"
        );
        let joined: String = chunks
            .iter()
            .map(|(_, content)| content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("out-line"), "stdout line persisted");
        for i in 0..3 {
            assert!(
                joined.contains(&format!("err-line-{i}")),
                "stderr line {i} persisted after the stdout EOF"
            );
        }
    }

    /// MAMBO-6-01 — `append_block` lands each block as its own chunk row
    /// in monotonic `seq` order, redacted exactly like streamed lines.
    #[test]
    fn append_block_writes_one_redacted_row_per_block_in_seq_order() {
        let sink = Recorder::default();
        let tail = TranscriptTail::new(
            Box::new(sink.clone()),
            TranscriptRedactor::new(vec!["s3cr3t-token".to_owned()]),
        );
        tail.append_block("[gateway request 1]\nprompt with s3cr3t-token inside");
        tail.append_block("[gateway response 1]\nmodel output");
        let chunks = chunks_of(&sink);
        assert_eq!(chunks.len(), 2, "one row per block");
        assert_eq!(
            chunks.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(),
            vec![0, 1],
            "monotonic seq from zero"
        );
        assert_eq!(
            chunks[0].1,
            format!("[gateway request 1]\nprompt with {REDACTION_MASK} inside"),
            "block lines pass the streamed-line redaction"
        );
        assert_eq!(chunks[1].1, "[gateway response 1]\nmodel output");
    }

    /// MAMBO-6-01 — blocks share the streamed byte budget: once the cap
    /// is hit the one truncation marker lands and later blocks are
    /// dropped; a failing sink latches degradation and never panics.
    #[test]
    fn append_block_honors_the_cap_and_degrades_on_sink_failure() {
        let sink = Recorder::default();
        let tail = TranscriptTail::new(Box::new(sink.clone()), TranscriptRedactor::new(Vec::new()));
        tail.append_block(&"x".repeat(TRANSCRIPT_CAP_BYTES));
        tail.append_block("after the cap");
        let chunks = chunks_of(&sink);
        assert_eq!(
            chunks.last().map(|(_, content)| content.as_str()),
            Some(TRUNCATION_MARKER),
            "the terminal truncation marker is the last persisted row"
        );
        assert!(
            !chunks.iter().any(|(_, content)| content == "after the cap"),
            "nothing persists past the cap"
        );

        let failing = Recorder {
            fail: true,
            ..Recorder::default()
        };
        let tail = TranscriptTail::new(
            Box::new(failing.clone()),
            TranscriptRedactor::new(Vec::new()),
        );
        let degradation = tail.degradation();
        tail.append_block("[gateway request 1]\nprompt");
        assert!(chunks_of(&failing).is_empty(), "nothing was persisted");
        assert!(
            degradation
                .lock()
                .expect("degradation lock")
                .as_deref()
                .is_some_and(|detail| detail.contains("write failed")),
            "the first failure latched the degradation slot"
        );
    }

    #[test]
    fn ephemeral_thinking_tokens_lines_are_omitted_from_tail_but_preserved_in_raw_pipe() {
        let sink = Recorder::default();
        let tail = TranscriptTail::new(Box::new(sink.clone()), TranscriptRedactor::new(Vec::new()));
        let input = concat!(
            "{\"type\":\"system\",\"subtype\":\"thinking_tokens\",\"estimated_tokens\":42}\n",
            "{\"type\":\"assistant\",\"message\":\"editing workflow.rs\"}\n",
            "{\"type\":\"system\", \"subtype\": \"thinking_tokens\", \"estimated_tokens\": 88}\n",
            "{\"type\":\"result\",\"subtype\":\"success\"}\n",
        );
        let raw = drain_with_tail(input.as_bytes(), Some(tail))
            .join()
            .expect("drain thread joins");
        assert_eq!(
            raw,
            input.as_bytes(),
            "evidence stdout pipe stays byte-identical"
        );
        let combined: String = chunks_of(&sink)
            .into_iter()
            .map(|(_, c)| c)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !combined.contains("thinking_tokens"),
            "per-token thinking telemetry must not consume stage_transcripts budget"
        );
        assert!(combined.contains("editing workflow.rs"));
        assert!(combined.contains("\"subtype\":\"success\""));
    }
}
