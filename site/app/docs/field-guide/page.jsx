import fs from 'node:fs/promises';
import path from 'node:path';
import { remark } from 'remark';
import remarkGfm from 'remark-gfm';
import remarkHtml from 'remark-html';
import SiteNav from '../../../components/SiteNav';
import SiteFooter from '../../../components/SiteFooter';

export const metadata = {
  title: 'Field Guide: Building an AI Software Factory — MAMBO Docs',
  description:
    'Lessons, pitfalls, and resolutions from building MAMBO (Mostly Autonomous, Managed Build Orchestration) — a working AI-native software factory. Written for an engineer or architect starting a similar build.',
  alternates: { canonical: 'https://mambo.build/docs/field-guide/' },
  openGraph: {
    title: 'Field Guide: Building an AI Software Factory — MAMBO',
    description:
      'Lessons, pitfalls, and resolutions from building a working AI-native software factory, junior-readable and citation-backed.',
    url: 'https://mambo.build/docs/field-guide/',
    type: 'article',
    images: ['https://mambo.build/og-image.png'],
  },
};

const REPO_BLOB = 'https://github.com/mario-guerra/mambo/blob/main/docs/';
const SNAPSHOT_DATE = '2026-12-01';

const NAV_LINKS = [
  { href: '/', label: 'HOME' },
  { href: '/#assembly-line', label: 'THE FACTORY' },
  { href: '/#incidents', label: 'INCIDENT LEDGER' },
  { href: '/#golden-path', label: '5-MIN RUN' },
  { href: '/architecture/', label: 'ARCHITECTURE' },
];

// The guide lives at docs/ in the repo; its relative links point at sibling
// repo documents. On the site those must resolve to GitHub, not to dead paths.
function rewriteRelativeLinks(html) {
  return html.replace(/href="([^"]+)"/g, (match, href) => {
    if (/^(#|https?:|mailto:)/.test(href)) return match;
    const clean = href.startsWith('./') ? href.slice(2) : href;
    return `href="${REPO_BLOB}${clean}"`;
  });
}

async function renderFieldGuide() {
  const mdPath = path.join(process.cwd(), 'content', 'software-factory-field-guide.md');
  const md = await fs.readFile(mdPath, 'utf8');
  const file = await remark()
    .use(remarkGfm)
    .use(remarkHtml, { sanitize: false })
    .process(md);
  return rewriteRelativeLinks(String(file));
}

export default async function FieldGuidePage() {
  const html = await renderFieldGuide();

  return (
    <>
      <SiteNav links={NAV_LINKS} domainBadge="mambo.build/docs" />

      <main>
        <section className="docs-mast">
          <div className="wrap">
            <div className="sec-kicker">MAMBO DOCS // FIELD GUIDE</div>
            <h1 className="mast-title">Building an AI Software Factory</h1>
            <div className="mast-tape">LESSONS · PITFALLS · RESOLUTIONS — CITATION-BACKED</div>
          </div>
        </section>

        <div className="docs-canvas">
          <div className="article-grid">
            <div className="snapshot-note">
              <strong>SNAPSHOT NOTICE:</strong> This page is a build-time rendering of{' '}
              <a href={`${REPO_BLOB}software-factory-field-guide.md`}>
                docs/software-factory-field-guide.md
              </a>{' '}
              (snapshot taken {SNAPSHOT_DATE}). The repository copy is the canonical,
              continuously maintained source of truth; if they disagree, trust the repo. SALSA
              was MAMBO&apos;s pre-rebrand working name; ticket IDs (<code>SALSA-N-NN</code>),{' '}
              <code>salsa/&lt;request-id&gt;</code> branches, and <code>SALSA_*</code> env vars
              are immutable history, and <code>mambo</code> is an identical alias (
              <a href="https://github.com/mario-guerra/mambo/blob/main/docs/naming-history.md">
                naming history
              </a>
              ).
            </div>

            <article className="guide" dangerouslySetInnerHTML={{ __html: html }} />
          </div>
        </div>
      </main>

      <SiteFooter className="docs-footer" />
    </>
  );
}
