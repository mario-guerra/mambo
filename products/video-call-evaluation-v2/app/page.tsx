/**
 * MAMBO-7528-02-01 scaffold placeholder. This member implements only the
 * process-local session-authority domain boundary (see src/authority/); no
 * browser-facing feature UI is in scope (see the ticket's "UI/UX" section).
 * The ratified visual design baseline lives at the product root
 * (../index.html, ../state-matrix.md, ../verified-facts.md) and is
 * preserved unmodified by this member.
 */
export default function Page() {
  return (
    <main>
      <h1>Rehearsal v2 — scaffold</h1>
      <p>
        No feature UI ships in this member. See{" "}
        <code>docs/mambo-7528-02-verified-facts.md</code> and{" "}
        <code>src/authority/</code> for the session-authority domain
        boundary this member implements.
      </p>
    </main>
  );
}
