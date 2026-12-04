import Link from 'next/link';
import Ticker from '../components/Ticker';
import SiteNav from '../components/SiteNav';
import { REPO_URL } from '../lib/repo-url';
import SiteFooter from '../components/SiteFooter';
import LogoMark from '../components/LogoMark';
import CopyButton from '../components/CopyButton';

const NAV_LINKS = [
  { href: '#control-plane', label: 'WHAT IT IS', external: true },
  { href: '#assembly-line', label: 'THE FACTORY', external: true },
  { href: '#incidents', label: 'INCIDENT LEDGER', external: true },
  { href: '#questions', label: '5 QUESTIONS', external: true },
  { href: '#golden-path', label: '5-MIN RUN', external: true },
  { href: '/architecture/', label: 'ARCHITECTURE' },
  { href: '/docs/field-guide/', label: 'DOCS' },
];

const GOLDEN_PATH_TEXT = `# 1. Boot self-hosted Rust + Restate + Postgres stack
git clone https://github.com/mario-guerra/mambo
cp infra/compose/.env.example infra/compose/.env
docker compose -f infra/compose/docker-compose.yml up -d

# 2. Lint ($0.00), plan, approve, execute
mambo ticket lint docs/tickets/my-ticket.md
mambo plan docs/tickets/my-ticket.md
mambo escalation list
mambo approve plan <request-id> --approver <you>
mambo execute <request-id>

# 3. Publish locally (rehearse first), inspect, verify
mambo publish <request-id> --target local --dry-run
mambo publish <request-id> --target local
# note: branches & env vars keep the pre-rebrand name SALSA
git diff main...salsa/<request-id>
mambo verify-chain`;

export default function Home() {
  return (
    <>
      <Ticker />
      <SiteNav links={NAV_LINKS} />

      <main>
        {/* ============ HERO — Blue Note poster ============ */}
        <section className="poster-hero">
          <div className="ghost-seq" aria-hidden="true">0282</div>
          <div className="poster-slash" aria-hidden="true" />

          <div className="wrap hero-stack">
            <div className="hero-top-meta">
              <span>
                MAMBO.BUILD · RUST CONTROL PLANE · #![FORBID(UNSAFE_CODE)] · INDUSTRIALIZES THE
                SOLO PROTOCOL
              </span>
              <a className="live-badge" href="/evidence/01a23d6e-282/">
                <span className="pulse-dot" />
                <span className="badge-seg">VERIFY-CHAIN: CLEAN</span>
                <span className="badge-seg">· INSPECT A SEALED RECORD →</span>
              </a>
            </div>

            <div className="monument-lockup">
              <LogoMark className="monument-m" width={178} height={164} idPrefix="hero" />
              <div>
                <h1 className="monument-word">MAMBO</h1>
                <div className="monument-tape">MOSTLY AUTONOMOUS · MANAGED BUILD ORCHESTRATION</div>
              </div>
            </div>

            <div className="hero-asymmetric">
              <div>
                <p className="hero-thesis">
                  A coding agent is a power tool. MAMBO is the factory that operates it—
                  <em>and merges itself when the evidence bar clears.</em>
                </p>
                <p className="hero-sub">
                  The entire thesis: <strong>untrusted agents, governed by policy and
                  evidence</strong>. A human-per-diff bottleneck turns a software factory back
                  into a harness. You
                  define the merge evidence bar—scaling with{' '}
                  <strong>blast radius × reversibility</strong>. When every independent check
                  clears on the hash chain, MAMBO ships. When doubt or risk spikes, it fails
                  closed and wakes you with a cryptographic receipt.
                </p>
                <div className="cta-row">
                  <a className="btn-cut" href="#assembly-line">SEE HOW THE FACTORY WORKS ↓</a>
                  <a className="btn-ghost" href="#golden-path">RUN LOCAL IN 5 MIN (ZERO GITHUB)</a>
                </div>
              </div>

              <aside className="hero-slip" aria-label="Hitchhiker's Guide epigraph and proof receipt">
                <div className="slip-stamp">● AUTO-MERGE BY EVIDENCE</div>
                <div className="slip-kicker">
                  <span>GUIDE ENTRY // REV 2.0</span>
                  <span>DON&apos;T PANIC</span>
                </div>
                <p className="slip-quote">
                  The entry for MAMBO reads <strong>Mostly Autonomous</strong>, not{' '}
                  <code>Autonomous</code>—because agents don&apos;t ship production-worthy
                  software without guardrails and guidance. MAMBO supplies both: an evidence
                  bar on every merge, escalation on blast radius or doubt, and{' '}
                  <code>mambo kill --all --yes</code> one command away.
                </p>
                <a className="slip-receipt-link" href="/evidence/01a23d6e-282/">
                  <div className="slip-receipt">
                    <span>RUN 01a23d6e · EVIDENCE SEQ 282</span>
                    <span style={{ color: 'var(--mambo-emerald-ink)' }}>$1.41 METERED · CONVERGED</span>
                  </div>
                </a>
                <p className="slip-caption">
                  An actual record from this factory&apos;s hash-chained evidence store: run id,
                  position in the chain, metered spend, and the verdict the pipeline earned.
                  Click it to inspect the verbatim record and recompute the hash yourself.
                </p>
              </aside>
            </div>
          </div>
        </section>

        {/* ============ 01 — WHAT IT IS ============ */}
        <section className="dark-section" id="control-plane">
          <div className="wrap">
            <div className="sec-kicker">01 // WHAT IT IS</div>
            <h2 className="sec-title">An agentic build control plane, not another coding agent.</h2>
            <p className="sec-lead">
              <strong>MAMBO — Mostly Autonomous, Managed Build Orchestration</strong> (
              <code>mambo.build</code>) is a self-hosted Rust control plane and system of record{' '}
              <strong>around</strong> coding-agent sessions. It consumes harnesses like Claude
              Code or Codex CLI inside isolated containers—swap the builder model in{' '}
              <code>routing.v2.toml</code> without touching the governance layer. Operator-owned,
              single-tenant, zero SaaS waitlist: a local Compose stack of Rust + Restate +
              Postgres + OTel.
            </p>

            <div className="pillar-grid">
              <article className="pillar-card">
                <div className="pillar-tag">EVIDENCE</div>
                <h3>Tamper-evident by grant, not by promise.</h3>
                <p>
                  Every stage verdict, artifact digest, cost, and merge decision lands in an
                  insert-only Postgres store linked by a gapless SHA-256 hash chain. The factory
                  writer role is <strong>denied</strong> <code>UPDATE</code>/<code>DELETE</code>{' '}
                  at the database grant level; <code>mambo verify-chain</code> proves it daily.
                </p>
              </article>
              <article className="pillar-card">
                <div className="pillar-tag">INDEPENDENCE</div>
                <h3>No model grades its own homework.</h3>
                <p>
                  Planning, critique, review, and test are separate schema-enforced stages
                  (<code>stage-contract.v0</code>, 70+ schema invariants). Evaluator model sets must
                  be provably disjoint from author model sets—checked on the evidence chain, not
                  by prompt convention.
                </p>
              </article>
              <article className="pillar-card">
                <div className="pillar-tag">GOVERNED SPEND</div>
                <h3>Budget enforcement before tokens leave the gateway.</h3>
                <p>
                  Per-request dollar caps ($5 plan / $15 build) plus a factory-wide daily ceiling
                  enforced by atomic Postgres reservation—tested at 64-way concurrency. Malformed
                  tickets fail offline lint at <strong>$0.00</strong>.
                </p>
              </article>
            </div>
          </div>
        </section>

        {/* ============ 02 — HOW THE FACTORY WORKS ============ */}
        <section className="dark-section deep" id="assembly-line">
          <div className="wrap">
            <div className="sec-kicker">02 // HOW THE FACTORY WORKS</div>
            <h2 className="sec-title">Ticket in. Evidence-bound branch out.</h2>
            <p className="sec-lead">
              Every change rides the same assembly line. Each station is a versioned contract;
              every verdict is appended to the hash chain. Gates fail closed—when a station
              can&apos;t prove its work, the line stops and escalates instead of guessing.
            </p>

            <div className="pipeline">
              <div className="pipe-row">
                <span className="pipe-num">S1</span>
                <h3 className="pipe-name">Intake &amp; lint<small>$0.00 · OFFLINE · DETERMINISTIC</small></h3>
                <p className="pipe-detail">
                  A ticket is a machine-readable spec. <code>mambo ticket lint</code> rejects
                  malformed or ungrounded tickets before a single model call—
                  <strong>lint the question before paying $40 for 42.</strong> A deterministic
                  classifier assigns a blast-radius tier (<code>T0</code>–<code>T3</code>) from
                  declared paths; no declared paths means the strictest tier.
                </p>
              </div>
              <div className="pipe-row">
                <span className="pipe-num">S2</span>
                <h3 className="pipe-name">Plan &amp; adversarial critique<small>ARCHITECT → CRITIQUE → REVISE → HAPPY-GATE (CLEAN-EXIT CHECK)</small></h3>
                <p className="pipe-detail">
                  One model writes the plan; a <strong>provably different model set</strong>{' '}
                  attacks it. Gates hold until defects clear or the loop exhausts and escalates
                  fail-closed—as it did after four consecutive holds for $2.06 on run{' '}
                  <a href="/evidence/01a23d66-278/"><code>01a23d66</code></a>.
                </p>
              </div>
              <div className="pipe-row">
                <span className="pipe-num">S3</span>
                <h3 className="pipe-name">Sandboxed execution<small>PINNED CONTAINERS · EGRESS ALLOWLIST</small></h3>
                <p className="pipe-detail">
                  Builder agents run in ephemeral Linux containers pinned by image digest, behind
                  a per-stage domain-allowlisted proxy, with scoped single-repo credentials
                  revoked at stage completion. No ambient laptop credentials, ever.
                </p>
              </div>
              <div className="pipe-row">
                <span className="pipe-num">S4</span>
                <h3 className="pipe-name">Independent review &amp; test<small>DISJOINT MODELS · IN-SANDBOX</small></h3>
                <p className="pipe-detail">
                  A disjoint reviewer and in-sandbox test runs verify the diff. Three-way digest
                  binding proves <code>plan == result-tree == commit</code>—the code that was
                  approved is the code that ships, byte for byte.
                </p>
              </div>
              <div className="pipe-row">
                <span className="pipe-num">S5</span>
                <h3 className="pipe-name">Deterministic publish guards<small>GITLEAKS · CARGO-DENY · DELETION GUARDS</small></h3>
                <p className="pipe-detail">
                  Before anything leaves the sandbox: pinned secret scans, dependency advisories,
                  and diff guards that refuse unexplained file deletions or test weakening.
                  Rehearse with zero side effects via <code>mambo publish --dry-run</code>.
                </p>
              </div>
              <div className="pipe-row">
                <span className="pipe-num">S6</span>
                <h3 className="pipe-name">Policy-gated merge<small>EVIDENCE BAR = f(BLAST RADIUS × REVERSIBILITY)</small></h3>
                <p className="pipe-detail">
                  No hardcoded human-in-the-loop ritual. When every required gate for the
                  change&apos;s tier clears on the hash chain, the ratified policy computes the
                  merge disposition: at full ratchet, <strong>an autonomous merge with zero
                  human touch</strong>, plus a permanent ≥10% post-merge sampling floor. Any gate
                  failure, or any touch of locked territory, halts fail-closed and wakes a named
                  approver with a cryptographic receipt.
                </p>
              </div>
            </div>

            <div className="merge-panel">
              <div className="merge-copy">
                <h3>The merge evidence bar, by tier.</h3>
                <p>
                  The operator authors the policy; the policy computes merge authority.{' '}
                  <strong>Autonomy is earned per change</strong>, not granted globally: the
                  evidence bar scales with how much damage a change could do and how cheaply it
                  can be undone.
                </p>
                <p>
                  Emergency override is one command, always: <code>mambo kill --all --yes</code> fences
                  running workflows, terminates sandboxes, and appends a signed kill record to
                  the chain.
                </p>
              </div>
              <table className="tier-table">
                <caption>WHAT THE RATIFIED POLICY COMPUTES AT FULL RATCHET, ALL MACHINE GATES GREEN</caption>
                <thead>
                  <tr>
                    <th scope="col">TIER</th>
                    <th scope="col">TERRITORY</th>
                    <th scope="col">DISPOSITION</th>
                  </tr>
                </thead>
                <tbody>
                  <tr>
                    <td>T0</td>
                    <td>Docs / config (trivially reversible)</td>
                    <td className="verdict-auto">● AUTONOMOUS MERGE</td>
                  </tr>
                  <tr>
                    <td>T1</td>
                    <td>Tests / tooling (reversible)</td>
                    <td className="verdict-auto">● AUTONOMOUS MERGE</td>
                  </tr>
                  <tr>
                    <td>T2</td>
                    <td>Production code (revertable)</td>
                    <td className="verdict-auto">● AUTONOMOUS MERGE</td>
                  </tr>
                  <tr>
                    <td>T3</td>
                    <td>.lockedfiles / migrations / auth (irreversible)</td>
                    <td className="verdict-human">■ NAMED HUMAN SIGN-OFF</td>
                  </tr>
                  <tr>
                    <td colSpan={2}>Any gate failure, any tier</td>
                    <td className="verdict-human">■ ESCALATED · FAIL-CLOSED</td>
                  </tr>
                </tbody>
                <tfoot>
                  <tr>
                    <td colSpan={3} className="tier-footnote">
                      Autonomy is earned: the ratchet starts at mandatory review, promotes on
                      30-outcome track records, and no tier auto-merges until automated revert
                      (and its test) exists for the repo class (risk-tiers.md, public).
                    </td>
                  </tr>
                </tfoot>
              </table>
            </div>
          </div>
        </section>

        {/* ============ 03 — PROOF BY INCIDENT ============ */}
        <section className="magazine-band" id="incidents">
          <div className="wrap">
            <div className="sec-kicker">03 // PROOF BY INCIDENT — NO HYPOTHETICALS</div>
            <h2 className="sec-title">Ask your agent harness for its incident ledger.</h2>
            <p className="sec-lead">
              Every number below is pulled straight from MAMBO&apos;s live SHA-256 hash-chained
              Postgres evidence store and escalations ledger—not a benchmark slide.
            </p>

            <div className="bento-poster">
              <article className="poster-tile tile-dark">
                <div>
                  <a className="tile-tag-link" href="/evidence/01a23d66-278/">
                    <div className="tile-tag" style={{ color: 'var(--mambo-vermilion)' }}>
                      RUN 01a23d66 · SEQ 278 · PLANNING GATES ↗
                    </div>
                  </a>
                  <div className="giant-stat" style={{ color: 'var(--mambo-vermilion)' }}>
                    4× HOLD
                  </div>
                  <h3>Refused an underspecified plan four times, then escalated at $2.06.</h3>
                </div>
                <p style={{ color: '#C2C8D0', marginTop: 14 }}>
                  The critique gate held once and the happy gate held three times, then the run
                  escalated fail-closed naming the exact defect: no fail-closed protocol for live
                  usage submissions — unmetered spend waiting to happen. No human caught it; the
                  pipeline did. A harness would have written the broken code.
                </p>
              </article>

              <article className="poster-tile tile-amber">
                <div>
                  <a className="tile-tag-link" href="/evidence/01a238d7-218/">
                    <div className="tile-tag">RUN 01a238d7 · SEQ 218 · THE DEEP THOUGHT FIX ↗</div>
                  </a>
                  <div className="giant-stat">$0.00</div>
                  <h3>Lint the question before paying $40 for 42.</h3>
                </div>
                <p style={{ marginTop: 14 }}>
                  Malformed tickets fail offline lint; missing pinned context halts
                  deterministically at context-snapshot with zero model calls and an honest{' '}
                  <code>abandoned</code> envelope.
                </p>
              </article>

              <article className="poster-tile tile-white">
                <div>
                  <a className="tile-tag-link" href="/evidence/01a232c7-92/">
                    <div className="tile-tag" style={{ color: 'var(--mambo-emerald-ink)' }}>RUN 01a232c7 · SEQ 92 ↗</div>
                  </a>
                  <div className="giant-stat" style={{ color: 'var(--mambo-emerald-ink)' }}>$3.04</div>
                  <h3>The factory repaired its own admission guard.</h3>
                </div>
                <p style={{ marginTop: 14 }}>
                  Coded in the Plane-A sandbox (the isolated Linux build sandbox), held twice by
                  the disjoint review model, remediated twice, passed on the third review, tested
                  green, and accepted on acceptance-test evidence.
                </p>
              </article>

              <article className="poster-tile tile-split">
                <div>
                  <a
                    className="tile-tag-link"
                    href="https://github.com/mario-guerra/mambo/blob/main/docs/enterprise-gap-ledger.md"
                  >
                    <div className="tile-tag" style={{ color: 'var(--mambo-vermilion)' }}>
                      EVENT E3-08 · DURABLE ADMISSION LEDGER ↗
                    </div>
                  </a>
                  <div className="giant-stat">2 DAYS</div>
                  <h3>Evidence caught stale container deployment skew before an outage.</h3>
                </div>
                <p style={{ marginTop: 14 }}>
                  A single SQL check against the new admission ledger exposed service images nine
                  merges behind <code>main</code> (&quot;restart ≠ redeploy&quot;). Rebuilding
                  surfaced a startup bug; the fix shipped through the factory as an ordinary
                  ticket—zero hand-patching.
                </p>
              </article>

              <article className="poster-tile tile-full">
                <div>
                  <div className="tile-tag" style={{ color: 'var(--mambo-amber)' }}>
                    GRANT-LEVEL IMMUTABILITY ·{' '}
                    <a
                      href="https://github.com/mario-guerra/mambo/blob/main/docs/architecture/adr/ADR-0007-observability.md"
                      style={{ color: 'inherit' }}
                    >
                      ADR-0007
                    </a>
                  </div>
                  <h3 style={{ marginTop: 8 }}>
                    Even the factory writer physically cannot rewrite history.
                  </h3>
                  <p style={{ color: '#B4BCC6' }}>
                    <code>evidence_records</code> is linked by a gapless SHA-256 hash chain
                    verified daily by <code>mambo verify-chain</code> and cross-checked against
                    OTel spans and CAS digests.
                  </p>
                </div>
                <pre className="proof-shell">
                  <span className="proof-cmd">
                    $ psql &quot;$FACTORY_WRITER_DATABASE_URL&quot; -c &apos;DELETE FROM evidence_records&apos;
                  </span>
                  {'\n'}
                  <span className="proof-denied">ERROR:  permission denied for table evidence_records</span>
                  {'\n\n'}
                  <span className="proof-cmd">$ mambo verify-chain --json</span>
                  {'\n'}
                  <span className="proof-clean">
                    {'{"status":"clean","records_checked":115,"last_seq":115}'}
                  </span>
                </pre>
              </article>
            </div>
          </div>
        </section>

        {/* ============ 04 — VERSUS ============ */}
        <section className="dark-section" id="versus">
          <div className="wrap">
            <div className="sec-kicker">04 // WHY NOT JUST USE CLAUDE CODE OR CODEX?</div>
            <h2 className="sec-title">Like asking why you need CI when you have a compiler.</h2>
            <p className="sec-lead">
              MAMBO does not compete with coding harnesses—it consumes them as{' '}
              <strong>untrusted agents, governed by policy and evidence</strong>: the same model
              never grades its own work, and no claim merges without an independent check on the
              hash chain. Swap the builder agent or frontier model in{' '}
              <code>routing.v2.toml</code> without touching the governance layer.
            </p>

            <div className="versus-grid">
              <div className="vs-col vs-harness">
                <span className="vs-stamp harness">CODING HARNESS // POWER TOOL</span>
                <ul className="vs-list">
                  <li>Ephemeral scrollback transcript you lose when the terminal closes</li>
                  <li>Same model plans, writes, and cheers &quot;All tests pass!&quot;</li>
                  <li>&quot;Watch your API bill&quot; — invoice-time discovery on overnight loops</li>
                  <li>Human-per-diff review bottleneck forever—or reckless blind merges</li>
                  <li>Ambient laptop credentials and open internet egress</li>
                </ul>
              </div>

              <div className="vs-col vs-mambo">
                <span className="vs-stamp mambo">MAMBO // GOVERNED CONTROL PLANE</span>
                <ul className="vs-list">
                  <li>
                    <strong>SHA-256 hash-chained Postgres evidence</strong> — every artifact,
                    cost, and verdict replayable in one query
                  </li>
                  <li>
                    <strong>Schema-enforced disjoint critique &amp; review</strong> — evaluators
                    cannot grade their own homework
                  </li>
                  <li>
                    <strong>Atomic daily USD reservation ledger</strong> — fail-closed admission
                    before a single overspend token leaves the gateway
                  </li>
                  <li>
                    <strong>Policy-gated autonomous merge</strong> — ships itself when the
                    blast-radius evidence bar clears; escalates with proof when it doesn&apos;t
                  </li>
                  <li>
                    <strong>Pinned Plane-A containers + egress allowlist</strong> + deterministic{' '}
                    <code>gitleaks</code>, <code>cargo-deny</code>, and deletion guards
                  </li>
                </ul>
              </div>
            </div>
          </div>
        </section>

        {/* ============ 05 — FIVE QUESTIONS + GOLDEN PATH ============ */}
        <section className="dark-section" id="questions" style={{ borderBottom: 'none' }}>
          <div className="wrap">
            <div className="sec-kicker">05 // THE FIVE ENTERPRISE BLOCKERS</div>
            <h2 className="sec-title">The questions harnesses can&apos;t answer are this product.</h2>

            <div className="swiss-index">
              <details className="idx-row" open>
                <summary>
                  <span className="idx-num">01</span>
                  <span className="idx-q">Who—or what policy—approved this merge?</span>
                  <span className="idx-plus">+</span>
                </summary>
                <div className="idx-ans">
                  Every merge carries either an explicit digest-bound human ratification or a
                  deterministic policy-engine verdict proving every required gate for that
                  blast-radius tier cleared—recorded permanently with rule ID, version, and
                  three-way SHA-256 binding (<code>plan == result-tree == commit</code>).
                </div>
              </details>

              <details className="idx-row">
                <summary>
                  <span className="idx-num">02</span>
                  <span className="idx-q">What did it cost—and what stops runaway spend?</span>
                  <span className="idx-plus">+</span>
                </summary>
                <div className="idx-ans">
                  Every invocation writes exact tokens, routing-table version, and USD actuals to
                  Postgres attribution tables. Per-request caps ($5 plan / $15 build) and a
                  factory-wide daily dollar ceiling reserve budget atomically before provider
                  calls—tested at 64-way concurrency.
                </div>
              </details>

              <details className="idx-row">
                <summary>
                  <span className="idx-num">03</span>
                  <span className="idx-q">What did the agent touch?</span>
                  <span className="idx-plus">+</span>
                </summary>
                <div className="idx-ans">
                  Stages execute inside ephemeral Linux containers pinned by image digest behind
                  a per-stage Squid domain allowlist. Deterministic diff guards reject
                  unexplained file deletions and test-weakening before any target mutation.
                </div>
              </details>

              <details className="idx-row">
                <summary>
                  <span className="idx-num">04</span>
                  <span className="idx-q">How do I audit it six months later?</span>
                  <span className="idx-plus">+</span>
                </summary>
                <div className="idx-ans">
                  Run <code>mambo evidence &lt;request-id&gt; --verify</code> to pull the entire
                  append-only chain, CAS artifacts, and OTel span cross-checks (
                  <code>mambo check consistency</code>). Because <code>factory_writer</code> has
                  no <code>UPDATE</code> or <code>DELETE</code> privileges, the audit trail
                  cannot be quietly scrubbed.
                </div>
              </details>

              <details className="idx-row">
                <summary>
                  <span className="idx-num">05</span>
                  <span className="idx-q">How do I turn it off right now?</span>
                  <span className="idx-plus">+</span>
                </summary>
                <div className="idx-ans">
                  <code>mambo kill --all --yes</code> immediately fences running Restate workflows,
                  terminates active Plane-A containers, and appends a signed kill record to the
                  evidence chain. Don&apos;t panic.
                </div>
              </details>
            </div>

            <div className="golden-poster" id="golden-path">
              <div>
                <div className="sec-kicker">06 // ADR-0010 LOCAL GOLDEN PATH</div>
                <h2 className="sec-title" style={{ fontSize: 'clamp(1.8rem, 3vw, 2.5rem)' }}>
                  Clone. One API key. Local branch in 5 minutes.
                </h2>
                <p className="sec-lead" style={{ marginBottom: 18, fontSize: '0.96rem' }}>
                  Operator-owned, single-tenant, zero SaaS lock-in, zero GitHub App ceremony
                  required to evaluate. Run the full Compose stack on your laptop against any
                  local repo.
                </p>
                <p className="golden-note">
                  → Local target default; opt-in GitHub App PRs when ready
                  <br />
                  → Any OpenAI-compatible commercial or local endpoint
                  <br />
                  → SALSA was MAMBO&apos;s pre-rebrand working name; <code>salsa/&lt;request-id&gt;</code>{' '}
                  branches and <code>SALSA_*</code> env vars are immutable history, and{' '}
                  <code>mambo</code> is an identical alias (
                  <a href={`${REPO_URL}/blob/main/docs/naming-history.md`}>naming history</a>)
                </p>
              </div>
              <div className="code-shell">
                <CopyButton text={GOLDEN_PATH_TEXT} />
                <pre>
                  <span className="code-comment"># 1. Boot self-hosted Rust + Restate + Postgres stack</span>
                  {'\n'}git clone https://github.com/mario-guerra/mambo
                  {'\n'}cp infra/compose/.env.example infra/compose/.env
                  {'\n'}docker compose -f infra/compose/docker-compose.yml up -d
                  {'\n\n'}
                  <span className="code-comment"># 2. Lint ($0.00), plan, approve, execute</span>
                  {'\n'}mambo ticket lint docs/tickets/my-ticket.md
                  {'\n'}mambo plan docs/tickets/my-ticket.md
                  {'\n'}mambo escalation list
                  {'\n'}mambo approve plan &lt;request-id&gt; --approver &lt;you&gt;
                  {'\n'}mambo execute &lt;request-id&gt;
                  {'\n\n'}
                  <span className="code-comment"># 3. Publish locally (rehearse first), inspect, verify</span>
                  {'\n'}mambo publish &lt;request-id&gt; --target local --dry-run
                  {'\n'}mambo publish &lt;request-id&gt; --target local
                  {'\n'}
                  <span className="code-comment"># note: branches &amp; env vars keep the pre-rebrand name SALSA</span>
                  {'\n'}git diff main...salsa/&lt;request-id&gt;
                  {'\n'}mambo verify-chain
                </pre>
              </div>
            </div>
          </div>
        </section>

        {/* ============ 07 — HOW IT SCALES ============ */}
        <section className="dark-section" id="scaling">
          <div className="wrap">
            <div className="sec-kicker">07 // HOW IT SCALES — CELLS, QUEUES, FEDERATED TRUST</div>
            <h2 className="sec-title">It scales the way a fab scales: more lines, shared process control.</h2>
            <p className="sec-lead">
              MAMBO scales by <strong>runs, not developers</strong> — people submit tickets,
              consume evidence, and disposition escalations; the factory does the rest. And the
              thesis compounds with headcount: human review attention is the one resource you
              can&apos;t hire linearly, and it&apos;s exactly what MAMBO spends by policy instead
              of by default.
            </p>

            <div className="pillar-grid">
              <article className="pillar-card">
                <div className="pillar-tag">A TEAM (2–10)</div>
                <h3>Policy changes, not architecture.</h3>
                <p>
                  Principals become plural with separation of duties — above a risk tier, the
                  submitter can&apos;t approve their own escalation. Budgets get owners from the
                  per-call attribution store. Integration becomes a merge queue gated by the
                  same deterministic checks that govern every run.
                </p>
              </article>
              <article className="pillar-card">
                <div className="pillar-tag">AN ORG (10–100)</div>
                <h3>Cells, like fab lines.</h3>
                <p>
                  One factory instance per team: its own evidence chain, budget ledger, blast
                  radius, and kill switch. A thin fleet plane aggregates evidence read-only and
                  distributes policy — it can misreport, never merge. Escalations route to code
                  owners; agent triage absorbs the mechanical 80%.
                </p>
              </article>
              <article className="pillar-card">
                <div className="pillar-tag">AN ENTERPRISE (100s+)</div>
                <h3>The evidence chain becomes the audit substrate.</h3>
                <p>
                  Golden-path cell provisioning, policy inheritance that only tightens, SSO
                  principals, chargeback for free from attribution — and a tamper-evident
                  per-change record that lets a regulated org say yes to agentic development
                  at all.
                </p>
              </article>
            </div>
            <p className="golden-note" style={{ marginTop: 18 }}>
              → Full model:{' '}
              <a href={`${REPO_URL}/blob/main/docs/architecture/scaling-model.md`}>
                docs/architecture/scaling-model.md
              </a>{' '}
              — cells, queues, and federated trust, including what breaks first and in what
              order.
            </p>
          </div>
        </section>

        {/* ============ 08 — READING ROOM ============ */}
        <section className="dark-section deep" id="reading-room">
          <div className="wrap">
            <div className="sec-kicker">08 // READING ROOM — DOCS &amp; PROVENANCE</div>
            <h2 className="sec-title">The docs live in the repo. Start here.</h2>
            <p className="sec-lead">
              Everything below is maintained in the repository and surfaced—never forked—by this
              site. Radical honesty included: the gap ledger records every known design gap, in
              public.
            </p>

            <div className="reading-grid">
              <Link className="read-card feature" href="/docs/field-guide/">
                <div>
                  <div className="read-tag">ON-SITE · LONG READ</div>
                  <h3>Field Guide: Building an AI Software Factory</h3>
                  <p>
                    A long read of lessons, pitfalls, and resolutions from building MAMBO—written
                    junior-readable, every claim traced to a repo document, every dollar figure
                    real. The one document to read before building your own factory.
                  </p>
                </div>
                <span className="read-meta">READ THE FIELD GUIDE →</span>
              </Link>

              <a className="read-card half" href={`${REPO_URL}/blob/main/docs/enterprise-gap-ledger.md`}>
                <div>
                  <div className="read-tag">GITHUB · RADICAL HONESTY</div>
                  <h3>Enterprise Gap Ledger</h3>
                  <p>
                    50+ recorded design gaps with enterprise remediations, maintained live. What
                    is n=1 today, what hardens it tomorrow—published, not hidden.
                  </p>
                </div>
                <span className="read-meta">OPEN THE LEDGER ↗</span>
              </a>

              <a className="read-card third" href={`${REPO_URL}/tree/main/docs/architecture`}>
                <div>
                  <div className="read-tag">GITHUB</div>
                  <h3>Architecture &amp; ADRs</h3>
                  <p>Reference architecture plus every accepted decision record.</p>
                </div>
                <span className="read-meta">BROWSE ↗</span>
              </a>

              <a className="read-card third" href={REPO_URL}>
                <div>
                  <div className="read-tag">GITHUB</div>
                  <h3>Source &amp; README</h3>
                  <p>
                    The Rust workspace, contracts, schemas, and compose stack. Clone it; the
                    golden path above is real.
                  </p>
                </div>
                <span className="read-meta">CLONE ↗</span>
              </a>

              <a className="read-card third" href="https://marioguerra.xyz/solo-protocol/">
                <div>
                  <div className="read-tag">LINEAGE</div>
                  <h3>The SOLO Protocol</h3>
                  <p>The methodology MAMBO industrializes—one operator, supervised autonomy.</p>
                </div>
                <span className="read-meta">READ ↗</span>
              </a>

              <Link className="read-card wide" href="/architecture/">
                <div>
                  <div className="read-tag">ON-SITE · INTERACTIVE</div>
                  <h3>The control plane, drawn</h3>
                  <p>
                    Five interactive architecture diagrams—system map, planning loop, plan-request
                    sequence, evidence data flow, request lifecycle—with guided views, pan/zoom,
                    and present mode. Generated from JSON sources in the repo.
                  </p>
                </div>
                <span className="read-meta">VIEW THE DIAGRAMS →</span>
              </Link>
            </div>
          </div>
        </section>

        {/* 09 — THE OPERATOR */}
        <section className="dark-section" id="operator" style={{ borderBottom: 'none' }}>
          <div className="wrap">
            <div className="sec-kicker">09 // THE OPERATOR — WHO RUNS THIS FACTORY</div>
            <h2 className="sec-title">Built by one operator. On purpose.</h2>
            <div className="operator-grid">
              <div className="operator-bio">
                <p className="sec-lead" style={{ marginBottom: 18 }}>
                  MAMBO is designed, built, and operated by <strong>Mario Guerra</strong> —
                  eighteen years shipping products, APIs, and AI systems. At Microsoft he led{' '}
                  <a href="https://typespec.io">TypeSpec</a>, the open-source API definition
                  language now behind nearly all Azure SDK generation. Before that he ran
                  Hexagon DSP tools engineering at Qualcomm. Today he architects AI products
                  in production and builds platforms like this one.
                </p>
                <p className="sec-lead" style={{ marginBottom: 0 }}>
                  MAMBO industrializes his{' '}
                  <a href="https://marioguerra.xyz/solo-protocol/">SOLO Protocol</a>: one
                  operator, a supervised factory, and evidence for every claim. If you want a
                  platform like this for your team - or want to argue about the architecture -
                  get in touch.
                </p>
              </div>
              <div className="operator-panel">
                <div className="operator-id">OPERATOR ID MG-77X · STATUS: ACTIVE</div>
                <div className="operator-links">
                  <a href="https://marioguerra.xyz/contact/">CONTACT ↗</a>
                  <a href="https://linkedin.com/in/mario-guerra">LINKEDIN ↗</a>
                  <a href="https://github.com/mario-guerra">GITHUB ↗</a>
                  <a href="https://x.com/_marioguerra_">X ↗</a>
                  <a href="https://marioguerra.xyz/blog/">BLOG ↗</a>
                </div>
              </div>
            </div>
          </div>
        </section>
      </main>

      <SiteFooter />
    </>
  );
}
