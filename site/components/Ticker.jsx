const ITEMS = [
  'MAMBO // MOSTLY AUTONOMOUS',
  '● POLICY-GATED AUTONOMOUS MERGE',
  '■ BREAK ON 2 DISJOINT CRITIQUE',
  '● SHA-256 INSERT-ONLY EVIDENCE',
  '■ $0.00 TICKET LINT REFUSALS',
  "● DON'T PANIC · $ mambo kill --all --yes",
];

// Marquee duplicates its track for a seamless -50% translate loop.
// Pauses on hover; disabled entirely under prefers-reduced-motion (globals.css).
export default function Ticker() {
  return (
    <div className="ticker-band" aria-hidden="true">
      <div className="ticker-track">
        {[...ITEMS, ...ITEMS].map((item, i) => (
          <span key={i}>{item}</span>
        ))}
      </div>
    </div>
  );
}
