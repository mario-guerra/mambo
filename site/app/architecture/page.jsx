import SiteNav from '../../components/SiteNav';
import { REPO_URL } from '../../lib/repo-url';
import SiteFooter from '../../components/SiteFooter';
import { asset } from '../../lib/base-path';

export const metadata = {
  title: 'Architecture — MAMBO (Mostly Autonomous, Managed Build Orchestration)',
  description:
    'Interactive architecture diagrams for MAMBO (mambo.build): control-plane system map, planning loop, plan-request sequence, evidence data flow, and request lifecycle — each with guided views, pan/zoom, and present mode.',
  alternates: { canonical: 'https://mambo.build/architecture/' },
  openGraph: {
    title: 'MAMBO Architecture — the control plane, drawn',
    description:
      'Five interactive diagrams grounded in the repository architecture and contracts: system map, planning loop, plan-request sequence, evidence data flow, and request lifecycle.',
    url: 'https://mambo.build/architecture/',
    type: 'website',
    images: ['https://mambo.build/og-image.png'],
  },
};

const ARTIFACTS_URL = `${REPO_URL}/tree/main/architecture-artifacts`;
const ARTIFACTS_BLOB = `${REPO_URL}/blob/main/architecture-artifacts`;

const NAV_LINKS = [
  { href: '/', label: 'HOME' },
  { href: '/#assembly-line', label: 'THE FACTORY' },
  { href: '/#incidents', label: 'INCIDENT LEDGER' },
  { href: '/docs/field-guide/', label: 'DOCS' },
];

// Mirrored, generated artifacts. Source of truth: architecture-artifacts/ in
// the repository (JSON → Archify HTML → PNG snapshot). Never hand-edit the
// copies under public/architecture/ — refresh them from the repo instead.
const DIAGRAMS = [
  {
    slug: 'factory-system.architecture',
    num: '01',
    kind: 'SYSTEM ARCHITECTURE',
    title: 'The control plane, end to end',
    body: (
      <>
        The full system map: the Rust control plane, the execution planes where agent sessions
        run, the model providers behind them, the evidence store, and the GitHub boundary. This
        is the one diagram that shows where governance lives — <em>around</em> the coding agents,
        not inside them. Start here if you are new to MAMBO&apos;s shape.
      </>
    ),
  },
  {
    slug: 'planning-loop.workflow',
    num: '02',
    kind: 'WORKFLOW',
    title: 'The planning loop',
    body: (
      <>
        Architect, critique, revise, happy-gate (the clean-exit check), policy, and the planning
        package — the workflow
        that turns a request into an evidence-backed plan. Revise always returns to critique, a
        critique <strong>GO</strong> is the only entry to the happy-gate, and exhausting the loop
        escalates to a human. This is where the disjoint adversarial critique premise becomes a
        concrete state machine.
      </>
    ),
  },
  {
    slug: 'plan-request.sequence',
    num: '03',
    kind: 'SEQUENCE',
    title: 'Anatomy of a plan request',
    body: (
      <>
        The message-by-message sequence of a single plan request: request normalization, policy
        admission, agent execution, and evidence retention. Useful for seeing exactly which
        component talks to which — and that every step lands in the evidence store before the
        request completes.
      </>
    ),
  },
  {
    slug: 'evidence-flow.dataflow',
    num: '04',
    kind: 'DATA FLOW',
    title: 'Where the evidence goes',
    body: (
      <>
        Request, stage, policy, and attribution data flowing into evidence storage and out to
        downstream consumers. The evidence chain is MAMBO&apos;s system of record — this diagram
        shows what feeds it and who reads it, from audit queries to{' '}
        <code>mambo verify-chain</code>.
      </>
    ),
  },
  {
    slug: 'request-lifecycle.lifecycle',
    num: '05',
    kind: 'LIFECYCLE',
    title: 'A request from admission to terminal state',
    body: (
      <>
        Every state a request can occupy: admission, governed execution, approval waits,
        checkpointing, and the terminal outcomes. The lifecycle makes the fail-closed posture
        visible — approval waits and checkpoints are first-class states, not afterthoughts.
      </>
    ),
  },
];

export default function ArchitecturePage() {
  return (
    <>
      <SiteNav links={NAV_LINKS} domainBadge="mambo.build/architecture" />

      <main>
        <section className="docs-mast">
          <div className="wrap">
            <div className="sec-kicker">MAMBO DOCS // ARCHITECTURE</div>
            <h1 className="mast-title">The control plane, drawn.</h1>
            <div className="mast-tape">5 DIAGRAMS · GUIDED VIEWS · PAN / ZOOM · PRESENT MODE</div>
          </div>
        </section>

        <section className="dark-section arch-section">
          <div className="wrap">
            <p className="sec-lead">
              Five diagrams grounded in the repository&apos;s reference architecture and
              contracts, rendered in the MAMBO Blue Note treatment. Each snapshot below opens as
              a <strong>full interactive document</strong> — guided views, pan/zoom, and present
              mode — best experienced on a desktop screen. On a phone, read the snapshots; they
              are complete.
            </p>

            <div className="arch-note">
              <strong>MIRRORED ARTIFACTS:</strong> these are generated renderings copied from{' '}
              <a href={ARTIFACTS_URL}>architecture-artifacts/</a> in the repository — the JSON
              sources there are the <strong>source of truth</strong>; HTML and PNG are built from
              them and refreshed, never hand-edited. If a diagram and the reference architecture
              disagree, the repo wins.
            </div>

            <div className="arch-list">
              {DIAGRAMS.map(({ slug, num, kind, title, body }, i) => (
                <article className="arch-item" key={slug} id={slug.split('.')[0]}>
                  <header>
                    <div className="sec-kicker">
                      {num} // {kind}
                    </div>
                    <h2 className="arch-title">{title}</h2>
                    <p className="arch-body">{body}</p>
                  </header>

                  <a
                    className="arch-figure"
                    href={asset(`/architecture/${slug}.html`)}
                    target="_blank"
                    rel="noopener"
                    aria-label={`Open the interactive ${title} diagram in a new tab`}
                  >
                    {/* Static PNG snapshot; the interactive HTML opens full-page. */}
                    <img
                      src={asset(`/architecture/${slug}.png`)}
                      alt={`${title} — MAMBO ${kind.toLowerCase()} diagram (static snapshot)`}
                      width={1800}
                      height={1200}
                      loading={i === 0 ? 'eager' : 'lazy'}
                      decoding="async"
                    />
                    <span className="arch-figure-cta">OPEN INTERACTIVE ↗</span>
                  </a>

                  <div className="arch-links">
                    <a
                      className="arch-link"
                      href={asset(`/architecture/${slug}.html`)}
                      target="_blank"
                      rel="noopener"
                    >
                      INTERACTIVE DOCUMENT ↗
                    </a>
                    <a className="arch-link muted" href={`${ARTIFACTS_BLOB}/${slug}.json`}>
                      JSON SOURCE OF TRUTH ↗
                    </a>
                  </div>
                </article>
              ))}
            </div>

            <p className="arch-foot">
              Maintenance contract: topology changes update these diagrams in the same change
              set, or the staleness is recorded in{' '}
              <a href={`${ARTIFACTS_BLOB}/README.md`}>architecture-artifacts/README.md</a>.
              Diagrams that
              silently contradict{' '}
              <a href={`${REPO_URL}/blob/main/docs/architecture/reference-architecture.md`}>
                the reference architecture
              </a>{' '}
              are defects.
            </p>
          </div>
        </section>
      </main>

      <SiteFooter className="docs-footer" />
    </>
  );
}
