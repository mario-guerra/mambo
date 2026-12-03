import fs from 'node:fs/promises';
import path from 'node:path';
import SiteNav from '../../../components/SiteNav';
import SiteFooter from '../../../components/SiteFooter';
import { EVIDENCE_RECORDS, getRecordBySlug } from '../../../lib/evidenceRecords';

const NAV_LINKS = [
  { href: '/', label: 'HOME' },
  { href: '/#assembly-line', label: 'THE FACTORY' },
  { href: '/#incidents', label: 'INCIDENT LEDGER' },
  { href: '/docs/field-guide/', label: 'DOCS' },
];

const ADR_URL =
  'https://github.com/mario-guerra/mambo/blob/main/docs/architecture/adr/ADR-0007-observability.md';

export function generateStaticParams() {
  return EVIDENCE_RECORDS.map(({ slug }) => ({ slug }));
}

export async function generateMetadata({ params }) {
  const { slug } = await params;
  const record = getRecordBySlug(slug);
  return {
    title: `Evidence Record — ${record.title} — MAMBO`,
    description: `A verbatim record from the MAMBO evidence chain: ${record.title}. Download the bytes and recompute the SHA-256 chain hash yourself.`,
    alternates: { canonical: `https://mambo.build/evidence/${record.slug}/` },
  };
}

export default async function EvidenceRecordPage({ params }) {
  const { slug } = await params;
  const record = getRecordBySlug(slug);
  const raw = await fs.readFile(
    path.join(process.cwd(), 'public', 'evidence', record.file),
    'utf8',
  );
  const pretty = JSON.stringify(JSON.parse(raw), null, 2);

  const verifySnippet = `curl -sO https://mambo.build/evidence/${record.file}
{ printf '${record.seq}\\n${record.prevHash}\\n'; cat ${record.file}; } | shasum -a 256
# expected: ${record.recordHash}`;

  return (
    <>
      <SiteNav links={NAV_LINKS} domainBadge="mambo.build/evidence" />
      <main className="evidence-page">
        <div className="wrap">
          <div className="sec-kicker">EVIDENCE STORE // VERBATIM RECORD</div>
          <h1 className="sec-title">{record.title}</h1>
          <p className="sec-lead">
            <strong>{record.heading}</strong> {record.context} Nothing here is a mock-up: this
            envelope was exported verbatim from the factory&apos;s insert-only Postgres evidence
            store, and the bytes below are the bytes the chain hashed.
          </p>

          <section>
            <h2>Chain position</h2>
            <table className="evidence-meta">
              <tbody>
                <tr>
                  <th scope="row">Chain seq</th>
                  <td><code>{record.seq}</code> (factory-wide, gapless, insert-only)</td>
                </tr>
                <tr>
                  <th scope="row">Previous record hash</th>
                  <td><code className="hash">{record.prevHash}</code></td>
                </tr>
                <tr>
                  <th scope="row">This record&apos;s hash</th>
                  <td><code className="hash">{record.recordHash}</code></td>
                </tr>
              </tbody>
            </table>
          </section>

          <section>
            <h2>What verifying this actually proves</h2>
            <p>
              An honest caveat first: the expected digest is printed on this same page, so a
              match does not prove the underlying events happened. It proves something narrower
              and more useful: the file you downloaded is byte-for-byte the record this site
              committed to, and neither can be quietly edited later. Try it: flip one character
              in the JSON and re-run the check. The digest moves, and the claim breaks in
              public.
            </p>
            <p>
              Per <a href={ADR_URL}>ADR-0007</a>, each record&apos;s hash is{' '}
              <code>SHA-256( decimal(seq) + LF + lowercase-hex(prev hash) + LF + envelope bytes )</code>.
              To check your copy:
            </p>
            <pre className="verify-snippet"><code>{verifySnippet}</code></pre>
            <p>
              The part you cannot see from one page is the chain. This digest is an input to
              record {record.seq + 1}&apos;s hash, which is an input to the one after that, all
              the way to the current head. Rewriting this record means rewriting every record
              after it, inside a Postgres store whose writer role is denied{' '}
              <code>UPDATE</code> and <code>DELETE</code> at the grant level.{' '}
              <code>mambo verify-chain</code> re-walks every link; this page publishes one of
              them so you can spot-check the recipe without trusting our tooling.
            </p>
          </section>

          <section>
            <h2>The envelope</h2>
            <p>
              Pretty-printed for reading. For verification always use the{' '}
              <a href={`/evidence/${record.file}`}>verbatim bytes</a> — whitespace is part of
              the hash.
            </p>
            <pre className="envelope-json"><code>{pretty}</code></pre>
          </section>

          <section>
            <h2>More published records</h2>
            <ul className="evidence-list">
              {EVIDENCE_RECORDS.filter((r) => r.slug !== record.slug).map((r) => (
                <li key={r.slug}>
                  <a href={`/evidence/${r.slug}/`}>{r.title}</a> — {r.heading}
                </li>
              ))}
            </ul>
          </section>
        </div>
      </main>
      <SiteFooter />
    </>
  );
}
