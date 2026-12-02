# SALSA-3-27 — Literal-aware brace scan in the publish test-function guard

**Sprint:** 3 · **Priority:** P0 · **Effort:** S · **Status:** PLANNED

**Depends on:** SALSA-3-05 (the guard this ticket repairs).

**Spec basis:** gap ledger row #43; SALSA-3-05 (deterministic diff
guards); ADR-0010 (guards hold for every publication target).

## 1. Why — a live false positive blocking the publish path

Publish admission's removed-test-function guard
(`crates/gh/src/admission.rs`, `annotated_functions`) sanity-checks
every modified `.rs` file by counting **raw `{` and `}` bytes** over
the whole file. That count includes braces inside string literals,
raw strings, char/byte literals, and comments, so any legitimate Rust
source whose literal braces don't happen to pair refuses with "Rust
source has unbalanced braces".

This is live, not hypothetical: `crates/salsa-cli/src/main.rs` on
`main` today counts 1608 `{` against 1609 `}` (e.g. the lone `}`
inside the string at the `pretty_json` test fixture, and the `b'{'`
/ `b'}'` byte literals in the JSON canonicalizer). The accepted
SALSA-3-25 member (execution `01a231ee-0864…`) modifies `main.rs` and
was refused at publish admission on 2026-12-01 — **every future
publication touching `main.rs` is equally blocked.** The file
compiles; its real braces balance. The guard's lexer is wrong, not
the source.

## 2. Required change

In `crates/gh/src/admission.rs`, make the removed-test-function
guard's lexical scan literal- and comment-aware: strip (or skip)
string literals, raw strings, char/byte literals, and comments before
counting brace depth and before scanning for `#[test]` /
`#[tokio::test]` attribute lines. No new dependencies; no behavior
change to any other admission check.

Additionally (gap ledger row #44, hit by the accepted SALSA-3-28
member on 2026-12-01): the attribute grammar must accept
**parameterized tokio test attributes** — a trimmed line of the form
`#[tokio::test(…)]` where `…` is any parenthesized argument list
closed on the same line (live examples on `main`:
`#[tokio::test(flavor = "multi_thread")]` and
`#[tokio::test(flavor = "multi_thread", worker_threads = 2)]` in
`crates/model-gateway/tests/live_codex_conformance.rs` and
`ledger_postgres.rs`). These are treated exactly like
`#[tokio::test]`: the following function name is extracted. All other
`#[test…`-shaped lines (e.g. `#[test_case(…)]`) keep refusing with
"unsupported test attribute form".

## 3. Acceptance criteria

1. [ ] The brace-balance scan in `annotated_functions` ignores braces
   that occur inside:
   - line comments (`//`) and block comments (`/* */`, including
     nested block comments),
   - string literals (`"…"`, with escape handling) and byte strings
     (`b"…"`). **Multiline strings are valid Rust (take 9 material
     defect):** a RAW newline inside a plain or byte string literal is
     legal and MUST be masked, not refused — `main` contains them
     today (`crates/gh/tests/http_api.rs` PEM fixture,
     `crates/contracts/src/ticket_lint.rs`, `crates/intake/src/lib.rs`,
     `crates/salsa-cli/tests/ticket_lint_cli.rs`). Backslash-newline
     continuation (`"…\` at end of line) likewise. Only a string still
     open at end of file refuses,
   - raw strings (`r"…"`, `r#"…"#`, any hash depth, and `br…` forms),
   - char and byte-char literals (`'{'`, `b'{'`).

   **Char-literal vs lifetime/label disambiguation (review finding,
   take 6):** an apostrophe opens a char literal ONLY when it lexes
   as one — `'x'`, `'\n'`, `'\\'`, `'\''`, `'\xNN'`, `'\u{…}'`.
   Lifetimes (`'a`, `&'static str`), loop labels (`'outer:`,
   `break 'outer`), and bounds (`T: 'a`) must NOT open a literal:
   pairing unrelated apostrophes masks everything between them and
   can hide a real `#[test]` from removal detection (a false
   NEGATIVE — the worst guard failure). Practical rule: after a
   non-`b` apostrophe, treat it as a char literal only if the content
   matches one char or one valid escape followed by a closing `'`;
   otherwise it is lifetime/label syntax — consume nothing.

   **This rule is COMPLETE as stated (take 10 material defect).**
   Implement it with NO additional contextual heuristics — no
   preceding-byte or surrounding-token allowlists. Take 10's
   preceding-byte heuristic (`{`/`}`/`;`) refused the VALID labeled
   expression `let value = 'label: loop { break 'label 1; };` — a
   material false positive on compiling Rust. When the content after
   an apostrophe does not lex as a complete char literal, the
   required verdict is always: **consume nothing and continue**. That
   is the correct, fail-closed-safe answer for lifetimes, labels, AND
   rustc-invalid fragments (`'x;` mid-line, a trailing `'x` at EOF):
   consume-nothing leaves every subsequent byte visible to the scan,
   so nothing can be masked. Review findings demanding refusal of
   rustc-invalid apostrophe fragments are non-material (see the
   materiality boundary below); complying with them by narrowing
   label recognition is itself a defect.

   **Literal-content rule — complete and closed (review findings,
   takes 6 and 8):** inside a char (`'…'`) or byte-char (`b'…'`)
   literal the scanner accepts exactly two forms:
   (a) ONE unescaped scalar that is not `\`, `'`, or a newline — and
   for `b'…'` the scalar must additionally be ASCII (≤ 0x7F);
   (b) ONE escape from the closed set `\n \r \t \0 \\ \' \"
   \xNN` (exactly two hex digits) plus, for non-byte char literals
   only, `\u{…}` with this EXACT content grammar (operator-verified
   against rustc 1.100, take 13): the brace content must START with a
   hex digit; after that, underscores may appear ANYWHERE — consecutive
   (`'\u{1__F680}'`) and trailing (`'\u{1F680_}'`) underscores are
   VALID Rust and MUST be accepted; only a LEADING underscore
   (`'\u{_1F680}'`) is invalid ("invalid start of unicode escape"), and
   per the hard rule below the verdict for it is consume-nothing, never
   an error. 1–6 hex digits total (underscores do not count). Required
   regression fixtures: both valid exotic forms accepted. Take 13
   rejected them — a material false positive on compiling source; the
   earlier "underscores between digits" phrasing was too narrow and is
   superseded by this grammar.

   HARD RULE (take 12 violation): the apostrophe-handling path has
   exactly TWO permitted outcomes — consume a valid single-scalar or
   single-escape char/byte literal, or consume NOTHING (lifetime/other).
   Returning an error (refusing the file) from any apostrophe-reached
   branch is FORBIDDEN, including for malformed escapes and multi-scalar
   forms; so is inspecting any byte after a would-be closing apostrophe
   to decide. Take 12 refused multi-scalar forms when the byte after the
   closing quote was whitespace or `;,)]}` — which refuses VALID Rust
   such as a one-line `fn f<'a>() -> char { ';' }` (lifetime earlier on
   the line makes the scanner meet `';'` via the non-literal path).
   Required regression: that one-line function must be accepted.

   Take 13 still shipped Err branches reached from the apostrophe path
   (malformed escape content, non-ASCII byte char). To be unambiguous:
   malformed escape content, non-ASCII byte-char content, and every
   other form that fails the closed grammar all take the SAME verdict —
   consume nothing. The guard's error arm must be unreachable from
   apostrophe handling.

   COMMIT DISCIPLINE (take 13 publish-fatal defect): the candidate
   must be EXACTLY ONE commit whose parent is the pinned base, subject
   `SALSA-3-27: <ticket title>`. Fix stages MUST amend (`git commit
   --amend`) rather than stack commits; a two-commit result or a
   drifted base is automatically unpublishable regardless of code
   quality (see §7).
   **RECONCILED POLICY (supersedes all earlier "refuse the file"
   wording for apostrophe forms — authoritative amendment after the
   take-14 plan critique correctly blocked on the contradiction):**
   the enumeration is applied PURELY LEXICALLY — no scalar-range or
   value checking is performed: forms that match the lexical grammar
   are consumed as literals even when rustc would reject their value
   (`'\xFF'`, `'\u{110000}'` — harmless, their spans contain no code).
   Anything reached from an apostrophe that does NOT lexically match —
   malformed escapes (`'\{'`, `'\q'`), non-ASCII byte-char content
   (`b'λ'`), multi-scalar forms, leading-underscore escapes — takes
   ONE verdict: consume nothing (lifetime-like text). The scanner's error arm is unreachable from
   apostrophe handling, full stop. This is provably safe: consuming
   nothing masks nothing, so no test annotation can be hidden; all
   such inputs are rustc-invalid source anyway (the enumeration covers
   every form rustc accepts), and the guard's corpus is
   compiler-accepted code by construction. Refusals in this guard come
   ONLY from: unterminated string/raw-string/block-comment at EOF,
   genuinely unbalanced code braces, and the attribute grammar.
2. [ ] The `#[test]` attribute/function-signature extraction operates on
   the same literal/comment-stripped view, so attribute-shaped text
   inside strings or comments cannot be mistaken for a real test
   attribute (today a string containing a bare `#[test…` line would
   refuse with "unsupported test attribute form").
3. [ ] **EVERY tracked `.rs` file in the repository (at the pinned
   base this ticket builds on) passes the scan** — not just
   `crates/salsa-cli/src/main.rs`. This MUST be enforced by a unit
   test in `crates/gh/src/admission.rs` that walks
   `git ls-files '*.rs'` from the workspace root and asserts
   `annotated_functions` refuses none of them. This test is the
   regression embodiment of gap #43/#44: three consecutive review
   cycles missed a corpus false positive (take 9: raw newlines in
   multiline strings refused 4 tracked files) that this test catches
   mechanically. A claimed false-positive review finding is material
   only with a corpus witness or a compiling fixture.
4. [ ] Genuinely unbalanced code braces still refuse, and removed-test
   detection still works: deleting a `#[test]` function between
   `before` and `after` still returns true.
5. [ ] Unit tests cover at minimum: a string containing a lone `}`; a
   `b'{'` byte literal; a raw string `r#"{"#` with an unpaired brace;
   a **zero-hash** raw string `r"{"` and byte raw string `br"}"`
   (their closing delimiter is the bare quote — a previous candidate
   consumed only hash-terminated closers and masked the rest of the
   file); line and block comments containing braces; a nested block
   comment; a **valid** escaped-quote string fixture containing a
   brace (`"\"}"`); a **multiline plain string literal containing a
   raw newline and a `}`** (PEM-style, take 9 regression); and a
   **valid** escaped character literal
   (`'\\'`, `'\''`) — fixtures must be real compilable Rust, each
   followed by a real `#[test]` function whose extraction is
   asserted; and a genuinely unbalanced source still refusing.
6. [ ] `#[tokio::test(flavor = "multi_thread")]` and
   `#[tokio::test(flavor = "multi_thread", worker_threads = 2)]`
   lines are accepted and the following function name extracted;
   `#[test_case(1)]`-style unknown attributes still refuse. Each case
   unit-tested. **Exact accepted grammar (review findings, take 6):**
   the trimmed line starts with `#[tokio::test(` and ends with `)]`;
   the argument region between them keeps paren depth ≥ 0 at every
   byte with final depth 0 relative to the opening paren, and NOTHING
   (not even whitespace-separated tokens) follows the final `)]` on
   the line. Malformed forms refuse: `#[tokio::test() junk]`,
   `#[tokio::test() extra())]`, `#[tokio::test(a))(]`.
7. [ ] Regression tests for the disambiguation rules: a real
   `#[test]` function BETWEEN two lifetime-bearing declarations
   (`fn a<'x>(v: &'x str) …`) is extracted, and its removal is
   detected; a lone label (`'outer: loop { break 'outer; }`) does not
   mask subsequent code; a malformed escape (`'\{'`) consumes nothing
   and masks nothing (the stray `{` counts as a code brace — reconciled
   policy, criterion 1); a non-ASCII byte-char literal (`b'λ'`)
   consumes nothing (its trailing quote is then lifetime-like text,
   and a following `#[test]` function is still extracted); a labeled loop
   expression in `let` position
   (`let value = 'label: loop { break 'label 1; };`) is accepted
   with its braces counted (take 10 regression); an unterminated
   apostrophe fragment (`const X: char = 'x;`) is treated as
   lifetime-like text — consumed as nothing, NOT refused — and a
   `#[test]` function following it is still extracted.
8. [ ] No other admission behavior changes. Declarations, deletion and
   test-path findings are untouched.
9. [ ] **ETXTBSY-immune scan test helpers (takes 11/15 root cause).**
   The corpus test required by criterion 3 spawns `git` subprocesses
   inside the `gh` test binary; a forked child can briefly inherit the
   write handle of a fake-tool binary that a concurrently running
   `crates/gh/src/scan.rs` test has just written, making that test's
   exec fail with `Text file busy` (os error 26). This killed the
   deterministic test stage in takes 11 and 15 on otherwise-sound
   candidates. Because this ticket's required test introduces the
   interaction, this ticket fixes it.

   **Required mechanism (supersedes the earlier "retry on ETXTBSY"
   prescription, which was unimplementable test-side — the exec
   happens inside production `run_bounded` when tests exercise it, so
   a retry would have to live in production code; take 16 was
   correctly held for exactly that):** serialize, don't retry. Add a
   shared static mutex in `gh` test-support code (poison-tolerant,
   e.g. `lock().unwrap_or_else(PoisonError::into_inner)`). EVERY
   `scan.rs` test that writes-then-executes a fake tool binary holds
   it for the test's full duration, and the criterion-3 corpus test
   holds it while spawning `git`. With no concurrent subprocess
   activity in the test binary, no forked child can inherit a
   just-written fake tool's write handle, so ETXTBSY cannot occur.
   Production code in `scan.rs` (including the `run_bounded` spawn
   path) must remain BYTE-IDENTICAL — no new abstractions, no
   `cfg(test)` branches in production functions. Test-code changes in
   `scan.rs` and the new test-support mutex are the ONLY permitted
   changes outside `admission.rs`, and they must be declared in the
   change set.

**Review materiality boundary (operator ruling after take 8).** The
guard's input corpus is compiler-accepted source *by construction*:
both the `before` (main) and `after` (tested candidate) versions of
every scanned file have already passed `cargo test --workspace`, so
rustc-invalid literal forms can never reach this scanner in
production. The behavior set enumerated in criteria 1–8 — including
the closed literal-content rule and its RECONCILED consume-nothing
verdict for everything outside the enumeration (criterion 1) — is the
COMPLETE required behavior for this ticket. A review finding that
demands lexer behavior beyond this enumeration is material (blocking)
ONLY if it demonstrates a false NEGATIVE — a masked test-annotation
addition or removal — on source that rustc accepts, OR a false
POSITIVE (refusal) on source that rustc accepts. Findings concerning
the scanner's acceptance of rustc-invalid input are already satisfied
by the consume-nothing rule and must be classified as non-blocking;
demanding that the scanner REFUSE rustc-invalid forms contradicts
criterion 1 and is itself a defective finding.

**Fix-stage conflict rule (operator ruling after take 10).** If a
review finding demands behavior that contradicts this ticket's
enumerated criteria or the materiality boundary, the fix stage MUST
implement the TICKET, not the finding, and state the conflict in its
fix report instead of complying. Complying with a non-material
finding at the cost of a ticket criterion is itself a defect: in
take 10, hold 2 demanded contextual disambiguation for the
rustc-invalid fragment `'x;`, the fix complied with a preceding-byte
allowlist, and that allowlist refused valid labeled expressions —
converting reviewer noise into a material regression.

## 4. Hard constraint — the fix must publish through the UNFIXED guard

This candidate is itself published through today's byte-counting
guard, which tracks a **running depth over raw `{`/`}` bytes**: it
refuses if the depth ever goes negative mid-file AND if the final
depth is nonzero. Equal totals are NOT sufficient — a previous
accepted candidate was refused at publish (2026-12-01) because a
`}`-bearing fixture literal appeared before its `{` counterpart,
dipping the running depth negative while totals stayed 174/174.

The modified `crates/gh/src/admission.rs` must therefore satisfy a
**prefix-nonnegative, zero-final raw brace scan**: at every byte
position, `count('{') ≥ count('}')` so far, and equal at EOF. Order
your fixtures so any `{`-bearing literal precedes its `}`-bearing
pair (or pair braces within one literal/comment), and verify before
committing with:

```
python3 -c "
s=open('crates/gh/src/admission.rs','rb').read(); d=0
for i,b in enumerate(s):
    d += (b==123) - (b==125)
    assert d>=0, f'negative depth at byte {i}'
assert d==0, 'nonzero final depth'
print('raw brace scan OK')"
```

## 5. Out of scope

- Any change outside `crates/gh/src/admission.rs`.
- Rewriting the guard around a full Rust parser or new dependencies.
- Relaxing any other admission refusal.

## 6. Permitted new dependencies

None.

## 7. Amendment

(amended 2026-12-01, architect ruling after live execution escalation
`01a23206-6887-7275-b41d-ce598e62c32c`; same class as SALSA-3-25 §6 /
gap #38)

- **Every plan member must produce at least one commit beyond the
  pinned base.** The execution plane's acceptance contract requires a
  workload commit; read-only or evidence-only members cannot be
  accepted. This ticket's first live run proved it again: the
  converged plan's discovery member forbade commits, the agent obeyed,
  and the machinery escalated with "workload produced no commit
  beyond the pinned base" ($0.82 spent).
- **Discovery findings are delivered inside commit-producing
  members.** Any fact-finding this ticket needs is performed within
  the single member that also applies the §2 change and commits it.
  Standalone no-commit discovery members are forbidden in this
  ticket's decomposition.
- **Maintain exactly one candidate commit at all times.** Create your
  FIRST commit with a plain `git commit` — its parent must be the
  pinned base commit. Apply later changes with `git commit --amend`
  (never stack a second commit); a prior candidate was held solely
  for carrying two commits with the required subject. **NEVER run
  `--amend` before you have made your own commit: that rewrites the
  pinned base commit itself and the bundle export refuses the result
  with a prerequisite mismatch** (this exact mistake burned a prior
  run). Before finishing, verify `git rev-parse HEAD~1` prints the
  pinned base commit hash. Configure git author identity before
  committing.
- This does not change §2 scope, §3 acceptance criteria, or §5
  exclusions.

## 8. Done means

`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D
warnings`, `cargo test --workspace` all green from `crates/`; exactly
one commit, subject `SALSA-3-27: literal-aware brace scan in publish
test-function guard`, no trailers.
