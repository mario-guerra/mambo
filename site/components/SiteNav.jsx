'use client';

import { Fragment, useEffect, useRef, useState } from 'react';
import Link from 'next/link';
import LogoMark from './LogoMark';
import { REPO_URL } from '../lib/repo-url';

const MENU_ID = 'primary-nav-menu';

// Allow long badges like "mambo.build/architecture" to wrap after each slash
// on narrow screens instead of pushing the menu button past the viewport.
function BreakableBadge({ text }) {
  const parts = text.split('/');
  return parts.map((part, i) =>
    i === 0 ? (
      <Fragment key={i}>{part}</Fragment>
    ) : (
      <Fragment key={i}>
        /<wbr />
        {part}
      </Fragment>
    )
  );
}

export default function SiteNav({ links, domainBadge = 'mambo.build' }) {
  const [open, setOpen] = useState(false);
  const burgerRef = useRef(null);

  // Escape closes the mobile menu and restores focus to the toggle button.
  useEffect(() => {
    if (!open) return undefined;
    const onKeyDown = (event) => {
      if (event.key === 'Escape') {
        setOpen(false);
        burgerRef.current?.focus();
      }
    };
    document.addEventListener('keydown', onKeyDown);
    return () => document.removeEventListener('keydown', onKeyDown);
  }, [open]);

  const close = () => setOpen(false);

  return (
    <header className="nav">
      <div className="wrap nav-inner">
        <Link className="nav-brand" href="/" onClick={close}>
          <LogoMark idPrefix="nav" />
          <span>MAMBO</span>
          <span className="nav-domain"><BreakableBadge text={domainBadge} /></span>
        </Link>
        <button
          ref={burgerRef}
          type="button"
          className={`nav-burger${open ? ' is-open' : ''}`}
          aria-expanded={open}
          aria-controls={MENU_ID}
          aria-label={open ? 'Close navigation menu' : 'Open navigation menu'}
          onClick={() => setOpen((v) => !v)}
        >
          <span className="nav-burger-bar" aria-hidden="true" />
          <span className="nav-burger-bar" aria-hidden="true" />
          <span className="nav-burger-bar" aria-hidden="true" />
        </button>
        <nav
          id={MENU_ID}
          className={`nav-links${open ? ' is-open' : ''}`}
          aria-label="Primary"
        >
          {links.map(({ href, label, external }) =>
            external ? (
              <a key={href} href={href} onClick={close}>{label}</a>
            ) : (
              <Link key={href} href={href} onClick={close}>{label}</Link>
            )
          )}
          <a className="nav-pill" href={REPO_URL} onClick={close}>GITHUB ↗</a>
        </nav>
      </div>
    </header>
  );
}
