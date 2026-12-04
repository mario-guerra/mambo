import Link from 'next/link';
import { REPO_URL } from '../lib/repo-url';

export default function SiteFooter({ className = '' }) {
  return (
    <footer className={className}>
      <div className="wrap footer-poster">
        <div className="footer-meta">
          <strong>MAMBO</strong> (<a href="https://mambo.build">mambo.build</a> ·{' '}
          <span style={{ color: 'var(--mambo-cream)' }}>mostlyautonomous.dev</span>) — Mostly
          Autonomous, Managed Build Orchestration
          <br />
          Built in Rust (<code>#![forbid(unsafe_code)]</code>) · Industrializes the{' '}
          <a href="https://marioguerra.xyz/solo-protocol/">SOLO Protocol</a> · Built by{' '}
          <a href="https://marioguerra.xyz">Mario Guerra</a> (
          <a href="https://marioguerra.xyz/contact/">contact</a>)
          <br />
          <Link href="/docs/field-guide/" style={{ color: 'var(--mambo-amber)', textDecoration: 'none' }}>
            Field Guide
          </Link>{' '}
          ·{' '}
          <Link href="/architecture/" style={{ color: 'var(--mambo-amber)', textDecoration: 'none' }}>
            Architecture
          </Link>{' '}
          · <a href={REPO_URL}>GitHub (mario-guerra/mambo)</a> ·{' '}
          <a href={`${REPO_URL}/blob/main/docs/enterprise-gap-ledger.md`}>Enterprise Gap Ledger</a>
        </div>
        <div className="footer-panic">
          <strong>DON&apos;T PANIC.</strong>
          <span>$ mambo kill --all --yes · FAIL-CLOSED BY CONSTRUCTION</span>
        </div>
      </div>
    </footer>
  );
}
