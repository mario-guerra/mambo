import Link from 'next/link';
import LogoMark from './LogoMark';

const REPO_URL = 'https://github.com/mario-guerra/mambo';

export default function SiteNav({ links, domainBadge = 'mambo.build' }) {
  return (
    <header className="nav">
      <div className="wrap nav-inner">
        <Link className="nav-brand" href="/">
          <LogoMark idPrefix="nav" />
          <span>MAMBO</span>
          <span className="nav-domain">{domainBadge}</span>
        </Link>
        <nav className="nav-links" aria-label="Primary">
          {links.map(({ href, label, external }) =>
            external ? (
              <a key={href} href={href}>{label}</a>
            ) : (
              <Link key={href} href={href}>{label}</Link>
            )
          )}
          <a className="nav-pill" href={REPO_URL}>GITHUB ↗</a>
        </nav>
      </div>
    </header>
  );
}

export { REPO_URL };
