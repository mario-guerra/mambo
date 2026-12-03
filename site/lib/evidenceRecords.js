/**
 * Manifest of evidence records published verbatim under public/evidence/.
 * Every entry is a real row from the factory's insert-only Postgres evidence
 * store; `prevHash`/`recordHash` are the chain columns, and the file holds the
 * exact envelope bytes the chain hashed (verified byte-for-byte at export).
 * Hash recipe: ADR-0007 — SHA-256(decimal(seq) + LF + lowercase-hex(prev) + LF + bytes).
 */
export const EVIDENCE_RECORDS = [
  {
    slug: '01a23d6e-282',
    run: '01a23d6e',
    seq: 282,
    prevHash: '5c011f709213443a0596b9245634f865b4b2204af208d20a499d755728b0575b',
    recordHash: '8138e0235fade9ad1ef8800675ef3d95648bff6242e8d2bbe3165127b160380d',
    file: '01a23d6e-seq-282.json',
    title: 'Run 01a23d6e · chain seq 282',
    heading: 'The converged plan behind the front-page receipt.',
    context:
      'Terminal evidence envelope for planning run 01a23d6e: the plan for the video-call-evaluation product that cleared architect, adversarial critique, PM, ticket decomposition, and the happy gate with zero escalations, at $1.41 of metered model spend.',
  },
  {
    slug: '01a23d66-278',
    run: '01a23d66',
    seq: 278,
    prevHash: '962fc161ba394613553dbef08d1d2696bca7dba072c5cedadc5ed3a3d0a26dbe',
    recordHash: '40f58faf89b00a6a398e3bb88163774407add07256cc4ace3ec3cf1e71b79a69',
    file: '01a23d66-seq-278.json',
    title: 'Run 01a23d66 · chain seq 278',
    heading: 'The escalation record for a plan the gates refused four times.',
    context:
      'Evidence envelope for planning run 01a23d66: the adversarial critique gate held once and the happy gate held three times, then the run escalated fail-closed naming the exact defect — the plan had no idempotent, fail-closed protocol for live usage submissions, which would have allowed unmetered live spend. The operator amended the ticket; the next submission converged.',
  },
  {
    slug: '01a238d7-218',
    run: '01a238d7',
    seq: 218,
    prevHash: '74ba589d71c6369a56cabe3eaeb011d6472d598c32373b11b35a586b995ed0eb',
    recordHash: 'f8acdb9f5e55fc124296cff03a02ff528c4ed3c2ca530e67a984c83ff8b3fece',
    file: '01a238d7-seq-218.json',
    title: 'Run 01a238d7 · chain seq 218',
    heading: 'The $0.00 run: a deterministic halt before any model was paid.',
    context:
      'Evidence envelope for run 01a238d7: intake classification passed, then the deterministic context-snapshot stage failed on missing pinned context and the run was abandoned honestly — verdict fail, measure recorded, zero model calls, zero spend.',
  },
  {
    slug: '01a232c7-92',
    run: '01a232c7',
    seq: 92,
    prevHash: 'a9562d4fd5d8a94afcd30cda2213832264bc24912df708073d3e5e919ddf5448',
    recordHash: '943a6ab8c38db10f746a6a3f75e1d6380ae745b6668ad5d5f8d88ab958effb44',
    file: '01a232c7-seq-92.json',
    title: 'Run 01a232c7 · chain seq 92',
    heading: 'The factory repairing its own admission guard, under its own review gate.',
    context:
      'Terminal evidence envelope for execution run 01a232c7 (ticket SALSA-3-27-01): the factory rebuilt its own publish-admission scanning. The disjoint review model held the change twice, the fix stage remediated each time, the third review passed, tests went green, and the run was accepted on acceptance-test evidence at $3.04.',
  },
];

export function getRecordBySlug(slug) {
  return EVIDENCE_RECORDS.find((r) => r.slug === slug);
}
