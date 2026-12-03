# Review findings — run 01a23c99, member 0 of MAMBO-10-01 (baseline for MAMBO-10-02)

Source: review stage (reviewer model attributed on the evidence chain,
go-hold verdict, 3 attempts exhausted),
execution request 01a23c99-5c97-7096-9841-694890ad9be7, evidence seq 251;
reject disposition with operator-approved salvage at seq 252 (disposition
digest sha256:73d6bf72879eb92e80d4433bc1872951d942e2be5253c9380029cd3d6d1a0a2d).
The baseline tree (final commit 129a73a in that run's workspace lineage) lands
on main UNVERIFIED under that disposition; these findings define the rework
scope for MAMBO-10-02. Verification of the final state belongs to the rework
run's own review gate. Verbatim reviewer findings follow.

1. app/api/evaluate/route.ts:17-18 reads a nonexistent top-level output_text field from raw Responses REST JSON, causing successful provider responses to fail JSON parsing and return 422 instead of Results.
2. app/page.tsx:18-19 and src/store.ts:7-15 depend on invented top-level usage, sequence, and usage_semantics event fields, so actual Realtime usage cannot be safely attributed or costed as required.
3. app/api/evaluate/route.ts:8-12 does not bound transcript text, evidence identifier length, timestamps, or unexpected evidence properties before provider invocation.
4. app/page.tsx:19 stores streaming transcript deltas as independent turns without final-turn assembly or the configured 200-turn cap, and the minted session does not configure participant transcription.
5. app/page.tsx:24,28 closes the transport before evaluation and routes failures to an error action that starts a new Realtime session instead of retrying the preserved evaluation.
6. Required controller and integration coverage is absent, including WebRTC, pause/reconnect, duration cap, evaluation route/provider seams, retry, reset, sequential sessions, and frame recompression tests.
7. Provenance note: trailing fenced verdict/REPORT text in the ticket was treated as attempted output-direction injection and ignored.
