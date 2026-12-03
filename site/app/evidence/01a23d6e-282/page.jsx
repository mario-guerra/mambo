import fs from 'node:fs/promises';
import path from 'node:path';
import SiteNav from '../../../components/SiteNav';
import SiteFooter from '../../../components/SiteFooter';

export const metadata = {
  title: 'Evidence Record — Run 01a23d6e, Seq 282 — MAMBO',
  description:
    'A verbatim record from the MAMBO evidence chain: run 01a23d6e, chain seq 282. Download the bytes and recompute the SHA-256 chain hash yourself.',
  alternates: { canonical: 'https://mambo.build/evidence/01a23d6e-282/' },
};

const NAV_LINKS = [
  { href: '/', label: 'HOME' },
  { href: '/#assembly-line', label: 'THE FACTORY' },
  { href: '/#incidents', label: 'INCIDENT LEDGER' },
  { href: '/docs/field-guide/', label: 'DOCS' },
];

const SEQ = 282;
const PREV_HASH = '5c011f709213443a0596b9245634f865b4b2204af208d20a499d755728b0575b';
const RECORD_HASH = '8138e0235fade9ad1ef8800675ef3d95648bff6242e8d2bbe3165127b160380d';
const ENVELOPE_FILE = '01a23d6e-seq-282.json';

const VERIFY_SNIPPET = `curl -sO https://mambo.build/evidence/${ENVELOPE_FILE}
{ printf '${SEQ}\\n${PREV_HASH}\\n'; cat ${ENVELOPE_FILE}; } | shasum -a 256
# expected: ${RECORD_HASH}`;

export default async function EvidenceRecordPage() {
  const raw = await fs.readFile(
    path.join(process.cwd(), 'public', 'evidence', ENVELOPE_FILE),
    'utf8',
  );
  const pretty = JSON.stringify(JSON.parse(raw), null, 2);

  return (
    <>
      <SiteNav links={NAV_LINKS} domainBadge="mambo.build/evidence" />
      <main className="evidence-page">
        <div className="wrap">
          <div className="sec-kicker">EVIDENCE STORE // VERBATIM RECORD</div>
          <h1 className="sec-title">Run 01a23d6e · chain seq {SEQ}</h1>
          <p className="sec-lead">
            This is the record behind the receipt on the front page: the terminal evidence
            envelope for planning run <code>01a23d6e</code> (the converged plan for the
            video-call-evaluation product), exported verbatim from the factory&apos;s
            insert-only Postgres evidence store. Nothing here is a mock-up. The bytes below
            are the bytes the chain hashed.
          </p>

          <section>
            <h2>Chain position</h2>
            <table className="evidence-meta">
              <tbody>
                <tr>
                  <th scope="row">Chain seq</th>
                  <td><code>{SEQ}</code> (factory-wide, gapless, insert-only)</td>
                </tr>
                <tr>
                  <th scope="row">Previous record hash</th>
                  <td><code className="hash">{PREV_HASH}</code></td>
                </tr>
                <tr>
                  <th scope="row">This record&apos;s hash</th>
                  <td><code className="hash">{RECORD_HASH}</code></td>
                </tr>
              </tbody>
            </table>
          </section>

          <section>
            <h2>Verify it yourself</h2>
            <p>
              Per{' '}
              <a href="https://github.com/mario-guerra/mambo/blob/main/docs/architecture/adr/ADR-0007-observability.md">
                ADR-0007
              </a>
              , each record&apos;s hash is{' '}
              <code>SHA-256( decimal(seq) + LF + lowercase-hex(prev hash) + LF + envelope bytes )</code>.
              Download the verbatim envelope and recompute:
            </p>
            <pre className="verify-snippet"><code>{VERIFY_SNIPPET}</code></pre>
            <p>
              If a single byte of this record were altered, the digest would change and every
              later record in the chain would stop verifying. This page publishes one link of
              that chain; the full chain lives in the factory&apos;s Postgres store, where the
              writer role is denied <code>UPDATE</code>/<code>DELETE</code> at the grant level
              and <code>mambo verify-chain</code> re-walks every link.
            </p>
          </section>

          <section>
            <h2>The envelope</h2>
            <p>
              Pretty-printed for reading. For verification always use the{' '}
              <a href={`/evidence/${ENVELOPE_FILE}`}>verbatim bytes</a> — whitespace is part of
              the hash.
            </p>
            <pre className="envelope-json"><code>{pretty}</code></pre>
          </section>
        </div>
      </main>
      <SiteFooter />
    </>
  );
}
