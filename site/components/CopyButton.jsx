'use client';

import { useRef, useState } from 'react';

// The one interactive element on the landing page: copies the golden-path
// commands (passed as plain text) to the clipboard.
export default function CopyButton({ text }) {
  const [label, setLabel] = useState('COPY');
  const timer = useRef(null);

  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      setLabel('COPIED ✓');
      clearTimeout(timer.current);
      timer.current = setTimeout(() => setLabel('COPY'), 1800);
    } catch {
      setLabel('SELECT');
    }
  }

  return (
    <button className="copy-cut" type="button" onClick={copy}>
      {label}
    </button>
  );
}
