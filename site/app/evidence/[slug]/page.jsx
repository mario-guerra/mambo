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
            <h2>Why this page exists</h2>
            <p>
              This is what an audit trail for autonomous software development looks like. Every
              action, verdict, model invocation, and dollar in MAMBO lands in a tamper-evident
              evidence chain, so when an agent ships code with no human in the loop,
              <em> who approved this, what did review find, and what did it cost</em> has a
              durable answer that nobody can quietly rewrite afterward, operator included.
            </p>
            <p>
              The numbers cited on the homepage are not marketing copy. Each one links here, to
              the verbatim record behind it. That discipline has teeth: an early draft of this
              site invented its receipt numbers, and publishing the real records is exactly what
              caught it.
            </p>
            <details className="verify-details">
              <summary>For the skeptics: verify the bytes yourself</summary>
              <p>
                Per <a href={ADR_URL}>ADR-0007</a>, each record&apos;s hash is{' '}
                <code>SHA-256( decimal(seq) + LF + lowercase-hex(prev hash) + LF + envelope bytes )</code>.
                To check your copy:
              </p>
              <pre className="verify-snippet"><code>{verifySnippet}</code></pre>
              <p>
                A match proves the published file is byte-for-byte the record the chain sealed,
                and that neither can be edited later without the digest moving. This digest is
                also an input to record {record.seq + 1}&apos;s hash, and so on to the current
                head, so rewriting any record means rewriting every record after it, inside a
                Postgres store whose writer role is denied <code>UPDATE</code> and{' '}
                <code>DELETE</code> at the grant level. <code>mambo verify-chain</code> re-walks
                every link.
              </p>
            </details>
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
